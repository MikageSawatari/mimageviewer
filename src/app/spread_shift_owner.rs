//! Accepted viewer-local shift and its explicit action receipts. The service owns durable rows.
use super::*;
use crate::{book_scope::BookScopeKey, spread_shift::*};

/// A non-persistent exact pairing origin, owned by one items generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SpreadStep {
    pub(crate) start_idx: usize,
}

/// Only accepted changes to pairing meaning retire the exact origin.
/// Readers, preparation, refusals and failed adoptions never call this boundary.
pub(crate) fn retire_spread_step(step: &mut Option<SpreadStep>) {
    *step = None;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum ViewerShift {
    #[default]
    None,
    Ordinary(usize),
    Book(SpreadShiftState),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum ShiftCommand {
    #[default]
    Idle,
    Pending {
        sequence: u64,
        operation: ShiftOperation,
        clear: bool,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum FencedResume {
    #[default]
    Unprepared,
    Ready {
        key: crate::book_resume_key::BookResumeKey,
        position: Option<crate::book_resume_db::ReadingPosition>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ViewerSpreadShift {
    pub(crate) scope: Option<BookScopeKey>,
    pub(crate) state: ViewerShift,
    pub(crate) availability: PairingEditAvailability,
    operation_sequence: u64,
    command: ShiftCommand,
    resume: FencedResume,
    retained: RetainedReadoption,
    projection: Option<(
        Arc<file_type_resume::PreparedPageIdentityIndex>,
        Arc<Vec<usize>>,
    )>,
}

/// Retained adoption is a read dependency owned by this context, not the global hydration job.
#[derive(Default)]
enum RetainedReadoption {
    #[default]
    Idle,
    Reading {
        restore: Box<ViewerBookRestore>,
        started_at: std::time::Instant,
        modal_observation: SidecarModalObservation,
    },
}
impl Clone for RetainedReadoption {
    // Fork copies accepted session/layout only. A receiver is never shared with the new context.
    fn clone(&self) -> Self {
        Self::Idle
    }
}
impl std::fmt::Debug for RetainedReadoption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Idle => f.write_str("Idle"),
            Self::Reading { restore, .. } => {
                f.debug_tuple("Reading").field(&restore.receipt).finish()
            }
        }
    }
}
impl PartialEq for RetainedReadoption {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Idle, Self::Idle) => true,
            (Self::Reading { restore: left, .. }, Self::Reading { restore: right, .. }) => {
                left.receipt == right.receipt
            }
            _ => false,
        }
    }
}
impl Eq for RetainedReadoption {}

impl Default for PairingEditAvailability {
    fn default() -> Self {
        Self::Automatic
    }
}

impl ViewerSpreadShift {
    /// A materialized fork inherits accepted layout, never the source context's command.
    pub(crate) fn fork_accepted(&self) -> Self {
        let mut fork = self.clone();
        fork.command = ShiftCommand::Idle;
        fork.resume = FencedResume::Unprepared;
        if matches!(
            fork.state,
            ViewerShift::Book(SpreadShiftState::Adjusted {
                persistence: ShiftPersistence::Saving(_) | ShiftPersistence::SaveFailed,
                ..
            })
        ) {
            fork.session_only();
        }
        fork
    }

    /// The captured position serves only the open continuation's initial adoption.
    pub(crate) fn finish_fenced_book_resume(&mut self) {
        self.resume = FencedResume::Unprepared;
    }

    pub(crate) fn retained_readoption_pending(&self) -> bool {
        matches!(self.retained, RetainedReadoption::Reading { .. })
    }
    pub(crate) fn retained_readoption_started_at(&self) -> Option<std::time::Instant> {
        match self.retained {
            RetainedReadoption::Reading { started_at, .. } => Some(started_at),
            _ => None,
        }
    }
    pub(crate) fn offer_retained_readoption_modal_paint(&self) {
        if let RetainedReadoption::Reading {
            restore,
            started_at,
            modal_observation,
        } = &self.retained
        {
            modal_observation.offer_paint(
                *started_at,
                "spread_shift_retained_readoption",
                "Reading",
                restore.receipt.open_id,
                0,
            );
        }
    }
    pub(crate) fn confirm_retained_readoption_modal_paint(&self, ctx: &egui::Context) {
        if let RetainedReadoption::Reading {
            modal_observation, ..
        } = &self.retained
        {
            modal_observation.confirm_paint(ctx);
        }
    }
    pub(crate) fn cancel_retained_readoption(&mut self) {
        self.retained = RetainedReadoption::Idle;
    }
    pub(crate) fn invalidate_projection(&mut self) {
        self.cancel_retained_readoption();
        self.projection = None;
        self.command = ShiftCommand::Idle;
        if let ViewerShift::Book(SpreadShiftState::Adjusted {
            persistence: ShiftPersistence::Saving(_),
            ..
        }) = &self.state
        {
            self.session_only();
        }
    }
    pub(crate) fn detach_book_scope_for_ordinary_list(&mut self) {
        let anchor = self.anchor_idx();
        *self = Self {
            state: anchor.map_or(ViewerShift::None, ViewerShift::Ordinary),
            ..Default::default()
        };
    }
    pub(crate) fn anchor_idx(&self) -> Option<usize> {
        if self.availability != PairingEditAvailability::Automatic {
            return None;
        }
        match &self.state {
            ViewerShift::Ordinary(index) => Some(*index),
            ViewerShift::Book(SpreadShiftState::Adjusted {
                resolution: ShiftResolution::Resolved(index),
                ..
            }) => Some(*index),
            _ => None,
        }
    }

    pub(crate) fn session_only(&mut self) {
        if self.availability != PairingEditAvailability::Automatic {
            return;
        }
        self.cancel_retained_readoption();
        if let ViewerShift::Book(SpreadShiftState::Adjusted { persistence, .. }) = &mut self.state {
            *persistence = ShiftPersistence::SessionOnly;
        }
    }

    pub(crate) fn resolve(
        &mut self,
        index: &Arc<file_type_resume::PreparedPageIdentityIndex>,
        nav: &Arc<Vec<usize>>,
    ) -> bool {
        if self.availability != PairingEditAvailability::Automatic {
            return false;
        }
        if self
            .projection
            .as_ref()
            .is_some_and(|(old_index, old_nav)| {
                Arc::ptr_eq(old_index, index) && Arc::ptr_eq(old_nav, nav)
            })
        {
            return false;
        }
        self.projection = Some((Arc::clone(index), Arc::clone(nav)));
        let old = self.anchor_idx();
        if let (
            Some(scope),
            ViewerShift::Book(SpreadShiftState::Adjusted {
                anchor_ref,
                resolution,
                ..
            }),
        ) = (&self.scope, &mut self.state)
        {
            let resolved = anchor_ref
                .to_identity(scope)
                .ok()
                .and_then(|identity| index.resolve_shift_identity(&identity))
                .filter(|slot| nav.contains(slot));
            *resolution = resolved.map_or(ShiftResolution::NotInView, ShiftResolution::Resolved);
        }
        old != self.anchor_idx()
    }

    pub(crate) fn remap(&mut self, removed: &[usize]) {
        let remap = |idx: usize| match removed.binary_search(&idx) {
            Ok(_) => None,
            Err(shift) => Some(idx - shift),
        };
        self.remap_with(&remap);
    }

    pub(crate) fn remap_with(&mut self, remap: &impl Fn(usize) -> Option<usize>) {
        if self.availability != PairingEditAvailability::Automatic {
            return;
        }
        match &mut self.state {
            ViewerShift::Ordinary(idx) => {
                self.state = remap(*idx).map_or(ViewerShift::None, ViewerShift::Ordinary);
            }
            ViewerShift::Book(SpreadShiftState::Adjusted { resolution, .. }) => {
                if let ShiftResolution::Resolved(idx) = resolution {
                    *resolution =
                        remap(*idx).map_or(ShiftResolution::NotInView, ShiftResolution::Resolved);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn accept_write_reply(
        &mut self,
        reply: &ShiftWriteReply,
        memory: bool,
    ) -> Option<bool> {
        if self.availability != PairingEditAvailability::Automatic {
            return None;
        }
        let ShiftCommand::Pending {
            sequence,
            operation,
            clear,
        } = &self.command
        else {
            return None;
        };
        if *sequence != reply.sequence
            || operation != &reply.operation
            || self.scope.as_ref() != Some(&reply.scope)
        {
            return None;
        }
        let clear = *clear;
        if let ViewerShift::Book(SpreadShiftState::Adjusted { persistence, .. }) = &mut self.state {
            *persistence = if !memory {
                ShiftPersistence::SessionOnly
            } else if reply.status.is_ok() {
                ShiftPersistence::Saved(reply.sequence)
            } else {
                ShiftPersistence::SaveFailed
            };
        }
        self.command = ShiftCommand::Idle;
        Some(clear)
    }
}

pub(super) struct ViewerBookRestore {
    receipt: RestoreReceipt,
    reads: RestoreReadDependencies,
    resume_key: Option<crate::book_resume_key::BookResumeKey>,
    memory: ShiftMemoryPolicy,
    cause: ShiftRestoreCause,
    layout_eligibility: PairingEditAvailability,
}

impl ViewerBookRestore {
    #[cfg(test)]
    pub(super) fn open_id_for_test(&self) -> u64 {
        self.receipt.open_id
    }

    pub(super) fn refresh_memory_policy(
        &mut self,
        generation: u64,
        memory: bool,
        service: Option<&SpreadShiftService>,
        availability: PairingEditAvailability,
    ) {
        self.receipt.settings_generation = generation;
        self.receipt.shift_cutoff = service.map_or(0, |service| service.watermarks().admitted);
        self.memory = if memory {
            ShiftMemoryPolicy::Remember
        } else {
            ShiftMemoryPolicy::SessionOnly
        };
        self.layout_eligibility = availability;
        self.reads.refresh_shift_dependency(
            self.receipt.clone(),
            (memory && availability == PairingEditAvailability::Automatic)
                .then_some(service)
                .flatten(),
        );
    }
}

impl App {
    pub(crate) fn begin_retained_shift_readoption(&mut self, ctx: &egui::Context) {
        self.refresh_slideshow_sequence();
        if self.slideshow_shuffle_active()
            || self.pairing_edit_availability() != PairingEditAvailability::Automatic
            || !self.settings.remember_spread_shift_per_book
        {
            return;
        }
        self.spread_shift.cancel_retained_readoption();
        let id = self
            .frame_counter
            .wrapping_add(self.input_seq)
            .wrapping_add(1);
        let Some(mut restore) = self.capture_book_shift_restore(id, true) else {
            return;
        };
        match self.poll_book_shift_restore(&mut restore) {
            Ok(true) => return,
            Ok(false) => {
                self.spread_shift.retained = RetainedReadoption::Reading {
                    restore: Box::new(restore),
                    started_at: std::time::Instant::now(),
                    modal_observation: SidecarModalObservation::default(),
                }
            }
            Err(error) => {
                crate::logger::log(format!("retained spread shift restore failed: {error}"));
                self.show_feedback_warning(format!("見開き調整を復元できませんでした: {error}"));
                return;
            }
        }
        self.sanitize_input_for_started_sidecar_restore(ctx);
        ctx.request_repaint();
    }

    pub(crate) fn poll_retained_shift_readoption(&mut self, ctx: &egui::Context) {
        self.refresh_slideshow_sequence();
        let RetainedReadoption::Reading {
            mut restore,
            started_at,
            modal_observation,
        } = std::mem::take(&mut self.spread_shift.retained)
        else {
            return;
        };
        match self.poll_book_shift_restore(&mut restore) {
            Ok(true) => ctx.request_repaint(),
            Ok(false) => {
                self.spread_shift.retained = RetainedReadoption::Reading {
                    restore,
                    started_at,
                    modal_observation,
                };
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
            }
            Err(error) => {
                crate::logger::log(format!("retained spread shift restore failed: {error}"));
                self.show_feedback_warning(format!("見開き調整を復元できませんでした: {error}"));
            }
        }
    }

    pub(super) fn admit_imported_shift_read(
        &self,
        changed: bool,
    ) -> Option<(BookScopeKey, std::sync::mpsc::Receiver<ShiftReadReply>)> {
        if self.slideshow_shuffle_active()
            || self.pairing_edit_availability() != PairingEditAvailability::Automatic
            || !changed
            || !self.settings.remember_spread_shift_per_book
        {
            return None;
        }
        let scope = self.current_spread_shift_scope()?;
        let service = self.spread_shift_service.as_ref()?;
        let read = service.read_after(scope.clone(), service.watermarks().admitted);
        Some((scope, read))
    }

    pub(super) fn adopt_imported_shift_read(&mut self, scope: BookScopeKey, read: ShiftReadReply) {
        if self.slideshow_shuffle_active()
            || self.pairing_edit_availability() != PairingEditAvailability::Automatic
            || !self.settings.remember_spread_shift_per_book
            || self.current_spread_shift_scope().as_ref() != Some(&scope)
        {
            return;
        }
        let receipt = RestoreReceipt {
            open_id: self
                .frame_counter
                .wrapping_add(self.input_seq)
                .wrapping_add(1),
            context_id: self.spread_shift_context_id(),
            scope: scope.clone(),
            items_generation: self.items_generation,
            settings_generation: self.spread_shift_settings_generation,
            shift_cutoff: read.cutoff,
            resume_cutoff: 0,
        };
        let epoch = self
            .spread_shift_service
            .as_ref()
            .map_or(0, |service| service.maintenance_epoch_for(&scope));
        let state = match self.resolve_captured_automatic_shift(
            receipt,
            ShiftRestoreCause::RetainedReadoption,
            ShiftMemoryPolicy::Remember,
            Some(read),
            epoch,
        ) {
            Ok(state) => state,
            Err(error) => {
                crate::logger::log(format!("imported spread shift restore rejected: {error}"));
                return;
            }
        };
        retire_spread_step(&mut self.spread_step);
        self.spread_shift.scope = Some(scope);
        self.spread_shift.availability = PairingEditAvailability::Automatic;
        self.spread_shift.projection = None;
        self.spread_shift.command = ShiftCommand::Idle;
        self.spread_shift.state = if state == SpreadShiftState::None {
            ViewerShift::None
        } else {
            ViewerShift::Book(state)
        };
        self.invalidate_fullscreen_display_unit_owners();
        self.adopt_shift_layout_without_navigation();
    }

    pub(crate) fn spread_shift_anchor_idx(&self) -> Option<usize> {
        if self.slideshow_shuffle_active()
            || self.pairing_edit_availability() != PairingEditAvailability::Automatic
        {
            return None;
        }
        self.spread_shift.anchor_idx()
    }

    pub(crate) fn current_spread_shift_scope(&self) -> Option<BookScopeKey> {
        if self.extracted_result_surface().is_some()
            || self.book_bookmark_view_is_synthetic()
            || !self.page_order_locked_for_current_view()
            || self.snapshot.is_some()
        {
            return None;
        }
        let root = self.effective_folder()?;
        if let Some(nav) = &self.zip_nav {
            BookScopeKey::archive(root, nav.current()).ok()
        } else if self
            .items
            .first()
            .is_some_and(|item| matches!(item, GridItem::PdfPage { .. }))
        {
            BookScopeKey::document(root).ok()
        } else {
            BookScopeKey::folder(root).ok()
        }
    }

    pub(crate) fn spread_shift_context_id(&self) -> ViewerContextId {
        #[cfg(windows)]
        {
            self.projected_viewer_context_id()
        }
        #[cfg(not(windows))]
        {
            ViewerContextId::single_context()
        }
    }

    pub(super) fn begin_book_shift_restore(&mut self, open_id: u64) -> Option<ViewerBookRestore> {
        self.capture_book_shift_restore(open_id, false)
    }

    /// A completed composition removal creates exactly one new Automatic readoption.
    /// OFF ignores dormant storage; ON resolves its identity using E's current rules.
    /// This transition carries no resume read or write and does not count as reading.
    pub(super) fn begin_composition_removed_shift_restore(
        &mut self,
        open_id: u64,
    ) -> Option<ViewerBookRestore> {
        if self.pairing_edit_availability() != PairingEditAvailability::Automatic {
            return None;
        }
        self.capture_shift_restore_for_cause(open_id, ShiftRestoreCause::CompositionRemoved)
    }

    pub(super) fn start_composition_removed_shift_restore(&mut self, open_id: u64) {
        let Some(mut restore) = self.begin_composition_removed_shift_restore(open_id) else {
            return;
        };
        self.spread_shift.cancel_retained_readoption();
        match self.poll_book_shift_restore(&mut restore) {
            Ok(true) => {}
            Ok(false) => {
                self.spread_shift.retained = RetainedReadoption::Reading {
                    restore: Box::new(restore),
                    started_at: std::time::Instant::now(),
                    modal_observation: SidecarModalObservation::default(),
                };
            }
            Err(error) => {
                crate::logger::log(format!("composition removed shift restore failed: {error}"));
                self.show_feedback_warning(format!("見開き調整を復元できませんでした: {error}"));
            }
        }
    }

    pub(super) fn capture_book_shift_restore(
        &mut self,
        open_id: u64,
        retained: bool,
    ) -> Option<ViewerBookRestore> {
        self.capture_shift_restore_for_cause(
            open_id,
            if retained {
                ShiftRestoreCause::RetainedReadoption
            } else {
                ShiftRestoreCause::FreshOpen
            },
        )
    }

    fn capture_shift_restore_for_cause(
        &mut self,
        open_id: u64,
        cause: ShiftRestoreCause,
    ) -> Option<ViewerBookRestore> {
        let availability = self.pairing_edit_availability();
        let retained = cause != ShiftRestoreCause::FreshOpen;
        if retained && availability != PairingEditAvailability::Automatic {
            return None;
        }
        let scope = self.current_spread_shift_scope();
        if !self.slideshow_shuffle_active()
            && !retained
            && availability == PairingEditAvailability::Automatic
        {
            self.spread_shift = ViewerSpreadShift {
                scope: scope.clone(),
                ..Default::default()
            };
        }
        self.spread_shift.availability = availability;
        let scope = scope?;
        let receipt = RestoreReceipt {
            open_id,
            context_id: self.spread_shift_context_id(),
            scope,
            items_generation: self.items_generation,
            settings_generation: self.spread_shift_settings_generation,
            shift_cutoff: self
                .spread_shift_service
                .as_ref()
                .map_or(0, |s| s.watermarks().admitted),
            resume_cutoff: self
                .book_resume_writer
                .as_ref()
                .map_or(0, |w| w.watermarks().admitted),
        };
        // Use the same root qualification and physical key as the resume producer,
        // including collapsed wrappers and converted archives.
        let resume_key = (!retained)
            .then(|| self.current_book_resume_key())
            .flatten();
        let memory = self.settings.remember_spread_shift_per_book;
        let reads = RestoreReadDependencies::admit(
            receipt.clone(),
            (memory
                && !self.slideshow_shuffle_active()
                && availability == PairingEditAvailability::Automatic)
                .then_some(self.spread_shift_service.as_ref())
                .flatten(),
            (!retained)
                .then_some(self.book_resume_writer.as_ref())
                .flatten(),
            resume_key.as_ref().map(|key| key.storage_key()).as_deref(),
        );
        Some(ViewerBookRestore {
            receipt,
            reads,
            resume_key,
            memory: if memory {
                ShiftMemoryPolicy::Remember
            } else {
                ShiftMemoryPolicy::SessionOnly
            },
            cause,
            layout_eligibility: availability,
        })
    }

    pub(super) fn poll_book_shift_restore(
        &mut self,
        restore: &mut ViewerBookRestore,
    ) -> Result<bool, String> {
        let availability = self.pairing_edit_availability();
        if restore.layout_eligibility != availability {
            restore.layout_eligibility = availability;
            restore.reads.refresh_shift_dependency(
                restore.receipt.clone(),
                (restore.memory == ShiftMemoryPolicy::Remember
                    && availability == PairingEditAvailability::Automatic)
                    .then_some(self.spread_shift_service.as_ref())
                    .flatten(),
            );
        }
        let mut current = restore.receipt.clone();
        current.context_id = self.spread_shift_context_id();
        current.items_generation = self.items_generation;
        current.settings_generation = self.spread_shift_settings_generation;
        let root = self
            .effective_folder()
            .ok_or("book scope changed during restore")?;
        current.scope = if let Some(nav) = &self.zip_nav {
            BookScopeKey::archive(root, nav.current())?
        } else {
            BookScopeKey::new(root, "")?
        };
        let epoch = self
            .spread_shift_service
            .as_ref()
            .map_or(0, |s| s.maintenance_epoch_for(&current.scope));
        // Classification owns shift-read admission. Keep this continuation (and
        // its independently admitted resume fence) alive until it is classified.
        if matches!(
            self.book_composition,
            book_composition_runtime::ViewerBookComposition::Preparing { .. }
        ) {
            if current != restore.receipt {
                return Err("book restore receipt changed during classification".into());
            }
            return Ok(false);
        }
        let Some(reads) = restore.reads.try_complete(&current, epoch)? else {
            return Ok(false);
        };
        // Fresh capture already seeded an empty session. Retained capture kept
        // its accepted session. Only a current read may replace either one;
        // an expired recipe is never evidence that the saved row is absent.
        if !self.slideshow_shuffle_active()
            && availability == PairingEditAvailability::Automatic
            && (restore.memory == ShiftMemoryPolicy::SessionOnly
                || matches!(reads.shift, CompletedShiftRead::Captured(_)))
        {
            let read = match reads.shift {
                CompletedShiftRead::Captured(read) => Some(read),
                CompletedShiftRead::Unrequested | CompletedShiftRead::Expired => None,
            };
            let state = self.resolve_captured_automatic_shift(
                current.clone(),
                restore.cause,
                restore.memory,
                read,
                epoch,
            )?;
            retire_spread_step(&mut self.spread_step);
            self.spread_shift.scope = Some(current.scope.clone());
            self.spread_shift.availability = availability;
            self.spread_shift.projection = None;
            self.spread_shift.command = ShiftCommand::Idle;
            self.spread_shift.state = if state == SpreadShiftState::None {
                ViewerShift::None
            } else {
                ViewerShift::Book(state)
            };
            self.invalidate_fullscreen_display_unit_owners();
            if restore.cause != ShiftRestoreCause::FreshOpen {
                self.adopt_shift_layout_without_navigation();
            }
        }
        if self.book_resume_writer.is_some()
            && let Some(key) = &restore.resume_key
        {
            self.spread_shift.resume = FencedResume::Ready {
                key: key.clone(),
                position: reads.resume,
            };
        }
        Ok(true)
    }

    /// Delegate policy, cause and saved/retained state to E. Only the actual saved
    /// anchor needs an identity/member proof: E never resolves any other page in
    /// this call. Narrowing the proof avoids an O(book-size) UI identity-map clone.
    fn resolve_captured_automatic_shift(
        &mut self,
        receipt: RestoreReceipt,
        cause: ShiftRestoreCause,
        memory: ShiftMemoryPolicy,
        read: Option<ShiftReadReply>,
        maintenance_epoch: u64,
    ) -> Result<SpreadShiftState, String> {
        let retained_state = match &self.spread_shift.state {
            ViewerShift::Book(state) => state.clone(),
            _ => SpreadShiftState::None,
        };
        let anchor = if memory == ShiftMemoryPolicy::Remember {
            read.as_ref().and_then(|read| read.row.as_ref())
        } else if cause == ShiftRestoreCause::RetainedReadoption {
            match &retained_state {
                SpreadShiftState::Adjusted { anchor_ref, .. } => Some(anchor_ref),
                _ => None,
            }
        } else {
            None
        };
        let identity_and_slot = anchor.and_then(|reference| {
            let identity = reference.to_identity(&receipt.scope).ok()?;
            let slot = self.page_identity_index.resolve_shift_identity(&identity)?;
            Some((identity, slot))
        });
        let identity_index =
            ShiftIdentityIndex::prepare(&receipt.scope, identity_and_slot.clone())?;
        let nav = self.get_nav_indices();
        let anchor_member = identity_and_slot
            .as_ref()
            .map(|(_, slot)| *slot)
            .filter(|slot| nav.contains(slot));
        let request = ResolveShiftRequest {
            scope: receipt.scope.clone(),
            manifest: ShiftManifest {
                generation: receipt.items_generation,
            },
            nav_order: ShiftNavOrder {
                // This synchronous adoption consumes the accepted generation now;
                // no delayed G reply or second navigation owner is introduced.
                generation: self.items_generation,
                indices: anchor_member.into_iter().collect::<Vec<_>>().into(),
            },
            identity_index,
            rules: self.accepted_spread_shift_rules(),
            cause,
            memory_policy: memory,
            layout_eligibility: self.pairing_edit_availability(),
            receipt,
        };
        let BookLayoutSource::Automatic { shift, .. } = resolve_book_layout_source::<()>(
            PreparedLayoutRecipe::Automatic {
                shift_read: read,
                retained_state,
                maintenance_epoch,
            },
            request,
        )?
        else {
            return Err("automatic shift resolver returned another recipe".into());
        };
        Ok(shift.state)
    }

    fn next_shift_operation(&mut self) -> ShiftOperation {
        self.spread_shift.operation_sequence = self.spread_shift.operation_sequence.wrapping_add(1);
        ShiftOperation {
            context_id: self.spread_shift_context_id(),
            items_generation: self.items_generation,
            operation_sequence: self.spread_shift.operation_sequence,
        }
    }

    fn persist_live_shift(&mut self, clear: bool) {
        if self.slideshow_shuffle_active()
            || self.pairing_edit_availability() != PairingEditAvailability::Automatic
        {
            return;
        }
        let Some(scope) = self.spread_shift.scope.clone() else {
            return;
        };
        let operation = self.next_shift_operation();
        let result = self
            .spread_shift_service
            .as_ref()
            .ok_or_else(|| "保存サービスがありません".to_owned())
            .and_then(|service| {
                if clear {
                    service.clear_shift(scope, operation.clone())
                } else {
                    let ViewerShift::Book(SpreadShiftState::Adjusted { anchor_ref, .. }) =
                        &self.spread_shift.state
                    else {
                        return Err("調整がありません".into());
                    };
                    service.set_shift(scope, anchor_ref.clone(), operation.clone())
                }
            });
        match result {
            Ok(sequence) => {
                self.spread_shift.command = ShiftCommand::Pending {
                    sequence,
                    operation,
                    clear,
                };
                if let ViewerShift::Book(SpreadShiftState::Adjusted { persistence, .. }) =
                    &mut self.spread_shift.state
                {
                    *persistence = ShiftPersistence::Saving(sequence);
                }
            }
            Err(error) => {
                if let ViewerShift::Book(SpreadShiftState::Adjusted { persistence, .. }) =
                    &mut self.spread_shift.state
                {
                    *persistence = ShiftPersistence::SaveFailed;
                }
                crate::logger::log(format!("spread shift admission failed: {error}"));
                self.show_feedback_warning(format!("見開き調整を保存できませんでした: {error}"));
            }
        }
    }

    pub(crate) fn set_live_spread_shift(&mut self, anchor_idx: usize) -> bool {
        if self.slideshow_shuffle_active() {
            self.show_feedback_toast("ランダム再生中は使えません".into());
            return false;
        }
        if self.pairing_edit_availability() != PairingEditAvailability::Automatic
            || self.spread_shift.retained_readoption_pending()
        {
            return false;
        }
        // Resolve the accepted target before changing the live draft. Hydration
        // and readoption use their separate read-only owners above.
        let scope = self.current_spread_shift_scope();
        let reference = if let Some(scope) = &scope {
            let reference = self
                .items
                .get(anchor_idx)
                .and_then(|item| {
                    crate::book_resume_db::PageIdentity::for_item(item, Some(&scope.logical_root))
                })
                .and_then(|identity| SpreadShiftPageRef::from_identity(scope, &identity).ok());
            let Some(reference) = reference else {
                self.show_feedback_warning("見開き調整の基点を保存できませんでした".into());
                return false;
            };
            Some(reference)
        } else {
            None
        };
        if !self.admit_book_append_followup_mutation() {
            return false;
        }
        let previous_anchor = self.spread_shift.anchor_idx();
        let had_step = self.spread_step.is_some();
        retire_spread_step(&mut self.spread_step);
        self.spread_shift.projection = None;
        self.spread_shift.scope = scope;
        if let Some(anchor_ref) = reference {
            self.spread_shift.state = ViewerShift::Book(SpreadShiftState::Adjusted {
                anchor_ref,
                resolution: ShiftResolution::Resolved(anchor_idx),
                persistence: ShiftPersistence::SessionOnly,
            });
            if self.settings.remember_spread_shift_per_book {
                self.persist_live_shift(false);
            } else {
                self.show_feedback_toast("見開きを1ページずらしました（この閲覧中のみ）".into());
            }
        } else {
            self.spread_shift.state = ViewerShift::Ordinary(anchor_idx);
            self.show_feedback_toast("見開きを1ページずらしました（この閲覧中のみ）".into());
        }
        if had_step || previous_anchor != Some(anchor_idx) {
            self.similar_panel.reset_info_target();
        }
        self.invalidate_fullscreen_display_unit_owners();
        true
    }

    /// Explicit reset after the existing synchronous base setter succeeds (Q3).
    pub(crate) fn reset_live_spread_shift(&mut self, explicit_clear: bool) -> bool {
        if self.slideshow_shuffle_active() {
            return false;
        }
        if self.pairing_edit_availability() != PairingEditAvailability::Automatic {
            return false;
        }
        let had_shift = !matches!(self.spread_shift.state, ViewerShift::None);
        let has_saved = self.spread_shift.scope.as_ref().is_some_and(|scope| {
            self.spread_shift_service
                .as_ref()
                .and_then(|service| service.observed_row(scope))
                .is_some()
        });
        let persists_clear = self.spread_shift.scope.is_some()
            && (had_shift || has_saved)
            && (explicit_clear || self.settings.remember_spread_shift_per_book);
        if (had_shift || persists_clear) && !self.admit_book_append_followup_mutation() {
            return false;
        }
        let had_step = self.spread_step.is_some();
        retire_spread_step(&mut self.spread_step);
        self.spread_shift.state = ViewerShift::None;
        self.spread_shift.projection = None;
        if had_shift || had_step {
            self.similar_panel.reset_info_target();
        }
        if persists_clear {
            self.persist_live_shift(true);
        } else if had_shift {
            self.show_feedback_toast("見開き調整を解除しました".into());
        }
        self.invalidate_fullscreen_display_unit_owners();
        had_shift || had_step
    }

    pub(crate) fn spread_shift_memory_setting_changed(&mut self, enabled: bool) {
        if self.settings.remember_spread_shift_per_book == enabled {
            return;
        }
        let availability = self.pairing_edit_availability();
        if !self.admit_book_append_followup_mutation() {
            return;
        }
        self.spread_shift_settings_generation =
            self.spread_shift_settings_generation.wrapping_add(1);
        self.settings.remember_spread_shift_per_book = enabled;
        if !self.slideshow_shuffle_active() && availability == PairingEditAvailability::Automatic {
            self.spread_shift.session_only();
        }
        if let Some(snapshot) = self.snapshot.as_mut() {
            snapshot.saved_viewing_state.shift.session_only();
        }
        #[cfg(windows)]
        self.make_at_rest_spread_shifts_session_only();
        if enabled
            && availability == PairingEditAvailability::Automatic
            && matches!(
                self.spread_shift.state,
                ViewerShift::Book(SpreadShiftState::Adjusted { .. })
            )
        {
            self.persist_live_shift(false);
        }
        self.refresh_pending_book_shift_memory_policy();
    }

    /// HUD memory changes are pairing actions. The global preferences hook above
    /// remains available without changing this composed book's dormant adjustment.
    pub(crate) fn set_spread_shift_memory_from_pairing(&mut self, enabled: bool) -> bool {
        if self.slideshow_shuffle_active() {
            self.show_feedback_toast("ランダム再生中は使えません".into());
            return false;
        }
        let availability = self.pairing_edit_availability();
        let rules = self.accepted_spread_shift_rules();
        if let PairingAdmission::Rejected(reason) = admit_pairing_action(
            PairingContextToken {
                rules: &rules,
                availability,
            },
            PairingAction::SetMemoryPolicy,
        ) {
            self.show_feedback_warning(reason.into());
            return false;
        }
        self.spread_shift_memory_setting_changed(enabled);
        true
    }

    pub(super) fn fenced_book_resume_key(
        &self,
        resume_key: &crate::book_resume_key::BookResumeKey,
    ) -> Option<Option<crate::book_resume_db::ReadingPosition>> {
        match &self.spread_shift.resume {
            FencedResume::Ready { key, position } if key == resume_key => Some(position.clone()),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) fn fenced_book_resume(
        &self,
        folder: &Path,
    ) -> Option<Option<crate::book_resume_db::ReadingPosition>> {
        self.fenced_book_resume_key(&crate::book_resume_key::BookResumeKey::legacy(folder))
    }

    #[cfg(test)]
    pub(crate) fn set_spread_shift_anchor_for_test(&mut self, anchor: Option<usize>) {
        self.spread_shift.projection = None;
        self.spread_shift.state = anchor.map_or(ViewerShift::None, ViewerShift::Ordinary);
    }
}

#[cfg(test)]
mod sidecar_restore_modal_tests {
    use super::*;

    #[test]
    fn retained_readoption_completion_reports_ui_discard_before_poll() {
        for (discard, max_passes) in [(false, 2), (true, 2), (true, 1)] {
            let capture = super::super::sidecar_restore::ModalPerfCapture::new();
            let ctx = egui::Context::default();
            super::super::sidecar_restore::warm_modal_for_test(&ctx);
            ctx.options_mut(|options| options.max_passes = max_passes.try_into().unwrap());
            let mut app = crate::app::setup_app_for_test();
            let folder = app.tmp.path().join("accepted-retained.pdf");
            app.current_folder = Some(folder.clone());
            app.items = vec![GridItem::PdfPage {
                pdf_path: folder.clone(),
                page_num: 0,
                content_type: None,
            }];
            app.thumbnails = vec![ThumbnailState::Pending];
            app.image_metas = vec![None];
            app.visible_indices = vec![0];
            app.page_identity_index =
                Arc::new(file_type_resume::PreparedPageIdentityIndex::prepare(
                    &app.items,
                    Some(&folder),
                    app.settings.file_type_visibility.clone(),
                ));
            let restore = app.capture_book_shift_restore(1, true).unwrap();
            let started_at = std::time::Instant::now();
            app.spread_shift.retained = RetainedReadoption::Reading {
                restore: Box::new(restore),
                started_at,
                modal_observation: SidecarModalObservation::default(),
            };
            let output = ctx.run_pass(Default::default(), |ctx| {
                if app.spread_shift.retained_readoption_pending() {
                    app.show_sidecar_restore_dialog_at(
                        ctx,
                        started_at + SIDECAR_RESTORE_MODAL_GRACE,
                    );
                    let RetainedReadoption::Reading {
                        modal_observation, ..
                    } = &app.spread_shift.retained
                    else {
                        unreachable!()
                    };
                    assert!(modal_observation.has_candidate());
                    assert!(capture.events().is_empty());
                    if discard {
                        ctx.request_discard("UI layout after retained Modal");
                    }
                    app.post_render_sidecar_restore(ctx);
                    assert!(
                        !app.spread_shift.retained_readoption_pending(),
                        "the actual retained poll must complete in this pass"
                    );
                    assert_eq!(
                        capture.events().len(),
                        usize::from(!discard || max_passes == 1)
                    );
                }
            });
            let shown = !discard || max_passes == 1;
            let events = capture.events();
            assert_eq!(events.len(), usize::from(shown));
            if shown {
                assert_eq!(events[0]["kind"], "sli_sidecar_modal_shown");
                assert_eq!(events[0]["source"], "spread_shift_retained_readoption");
                assert!(
                    output
                        .shapes
                        .iter()
                        .any(|shape| !matches!(shape.shape, egui::Shape::Noop))
                );
            } else {
                assert!(output.shapes.is_empty());
            }
            output.drop_without_applying_deltas();
        }
    }

    #[test]
    fn retained_readoption_child_helper_draw_keeps_observation_unseen() {
        let capture = super::super::sidecar_restore::ModalPerfCapture::new();
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("child-retained.pdf");
        app.current_folder = Some(folder.clone());
        app.items = vec![GridItem::PdfPage {
            pdf_path: folder,
            page_num: 0,
            content_type: None,
        }];
        app.spread_mode = crate::settings::SpreadMode::Ltr;
        let restore = app.capture_book_shift_restore(1, true).unwrap();
        let started_at = std::time::Instant::now();
        app.spread_shift.retained = RetainedReadoption::Reading {
            restore: Box::new(restore),
            started_at,
            modal_observation: SidecarModalObservation::default(),
        };
        let RetainedReadoption::Reading {
            modal_observation, ..
        } = &app.spread_shift.retained
        else {
            panic!("reading fixture")
        };
        let ctx = egui::Context::default();
        let child = egui::ViewportId::from_hash_of("retained modal child");
        let mut visible = false;
        for _ in 0..2 {
            let mut input = egui::RawInput {
                viewport_id: child,
                ..Default::default()
            };
            input.viewports.insert(
                child,
                egui::ViewportInfo {
                    parent: Some(egui::ViewportId::ROOT),
                    ..Default::default()
                },
            );
            let output = ctx.run_pass(input, |ctx| {
                assert_eq!(ctx.viewport_id(), child);
                app.show_sidecar_restore_dialog_at(ctx, started_at + SIDECAR_RESTORE_MODAL_GRACE);
                assert!(modal_observation.is_unseen());
                assert!(app.sidecar_restore_blocks_projected_context());
            });
            visible |= output
                .shapes
                .iter()
                .any(|shape| !matches!(shape.shape, egui::Shape::Noop));
            output.drop_without_applying_deltas();
        }
        assert!(visible, "child presentation must still draw after sizing");
        for discard in [false, true] {
            ctx.run_pass(Default::default(), |ctx| {
                if discard {
                    ctx.request_discard("root layout after retained child draw");
                }
                app.spread_shift
                    .confirm_retained_readoption_modal_paint(ctx);
                assert!(modal_observation.is_unseen());
            })
            .drop_without_applying_deltas();
        }
        assert!(capture.events().is_empty());
    }

    #[test]
    fn retained_readoption_uses_the_shared_modal_grace_and_keeps_input_gated() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("retained-modal.pdf");
        app.current_folder = Some(folder.clone());
        app.items = vec![GridItem::PdfPage {
            pdf_path: folder.clone(),
            page_num: 0,
            content_type: None,
        }];
        app.spread_mode = crate::settings::SpreadMode::Ltr;
        assert_eq!(
            app.current_spread_shift_scope(),
            Some(BookScopeKey::document(&folder).unwrap())
        );
        let restore = app.capture_book_shift_restore(1, true).unwrap();
        let started_at = std::time::Instant::now();
        let deadline = started_at + SIDECAR_RESTORE_MODAL_GRACE;
        app.spread_shift.retained = RetainedReadoption::Reading {
            restore: Box::new(restore),
            started_at,
            modal_observation: SidecarModalObservation::default(),
        };
        assert!(app.sidecar_restore_blocks_projected_context());
        let ctx = egui::Context::default();
        let early = ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.show_sidecar_restore_dialog_at(ctx, deadline - std::time::Duration::from_millis(1));
        });
        assert!(early.shapes.is_empty());
        assert!(
            early.viewport_output[&egui::ViewportId::ROOT].repaint_delay
                <= std::time::Duration::from_millis(1)
        );
        let sizing = ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.show_sidecar_restore_dialog_at(ctx, deadline);
        });
        assert!(!sizing.shapes.is_empty());
        assert!(
            sizing
                .shapes
                .iter()
                .all(|shape| matches!(shape.shape, egui::Shape::Noop))
        );
        let visible = ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.show_sidecar_restore_dialog_at(ctx, deadline);
        });
        assert!(
            visible
                .shapes
                .iter()
                .any(|shape| !matches!(shape.shape, egui::Shape::Noop))
        );
        assert!(app.sidecar_restore_blocks_projected_context());
        early.drop_without_applying_deltas();
        sizing.drop_without_applying_deltas();
        visible.drop_without_applying_deltas();
    }
}

#[cfg(test)]
mod composition_tests {
    include!("spread_shift_composition_tests.rs");
}
