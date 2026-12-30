//! One context-owned read/projection transaction; workers prepare rows and edit identities.
//! The accepted immutable record travels with its viewer, including parked and snapshot views.
use super::App;
use crate::book_composition::{
    AcceptedCompositionProjection, CompositionPrepareReply, CompositionProjectionOutcome,
    CompositionToken, PageDomain, StoredComposition,
};
use crate::book_scope::BookScopeKey;
use std::sync::{Arc, mpsc};

#[derive(Clone, Debug, Default)]
pub(crate) enum BookCompositionSource {
    #[default]
    Unavailable,
    Archive {
        tree: Arc<crate::zip_tree::ZipTree>,
        prefix: Vec<String>,
        display_prefix: Vec<String>,
    },
    Document {
        count: u32,
        metadata: Option<(i64, i64)>,
        physical_source: std::path::PathBuf,
        /// Retain the immutable EPUB generation used for the installed source.
        read_target: Option<crate::pdf_loader::ReadTarget>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ProjectionAdoptionCause {
    #[default]
    Normal,
    ProjectionRefresh,
}

#[derive(Clone, Debug, Default)]
pub(crate) enum ProjectionOrigin {
    #[default]
    Fresh,
    IgnoreThisOpen {
        source: BookCompositionSource,
    },
    Refresh {
        source: BookCompositionSource,
        previous: Option<Arc<AcceptedCompositionProjection>>,
        anchor: Option<crate::book_resume_db::PageIdentity>,
        previous_order: Arc<[(usize, crate::book_resume_db::PageIdentity)]>,
    },
}

impl ProjectionOrigin {
    /// The FIFO write, worker read and adoption use the same row-replacement contract.
    fn replaces_rows(&self, composed: bool) -> bool {
        composed
            || matches!(self, Self::IgnoreThisOpen { .. })
            || matches!(
                self,
                Self::Refresh {
                    previous: Some(_),
                    ..
                }
            )
    }
}

pub(crate) struct BookProjectionReply {
    pub(crate) trace: crate::book_composition::CompositionTrace,
    pub(crate) rows: super::book_materialization::MaterializedBookRows,
    pub(crate) landing: Option<usize>,
    /// Complete, including unrotated pages, in the prepared rows' index domain.
    pub(crate) rotations: std::collections::HashMap<usize, crate::rotation_db::Rotation>,
    pub(crate) rotation_invalidation_revision: u64,
    pub(crate) edits: Option<super::page_edit_snapshot::StablePageEditProjection>,
    pub(crate) automatic_preferences: Option<AutomaticBookPreferences>,
    pub(crate) refresh_landings: std::collections::HashMap<usize, Option<usize>>,
    pub(crate) saved_trim: Option<crate::view_trim_db::ViewTrimWriteBatch>,
}

pub(crate) struct AutomaticBookPreferences {
    stored: crate::spread_db::StoredSpreadState,
    document_direction: Option<crate::pdf_loader::PdfReadingDirection>,
}

#[derive(Default)]
pub(crate) enum ViewerBookComposition {
    #[default]
    Automatic,
    Ignored {
        scope: BookScopeKey,
        // Keep the installed EPUB generation read lease until this view retires.
        _source: BookCompositionSource,
        generation: u64,
    },
    Preparing {
        scope: BookScopeKey,
        receiver: mpsc::Receiver<CompositionPrepareReply>,
        origin: Box<ProjectionOrigin>,
    },
    Projecting {
        scope: BookScopeKey,
        token: CompositionToken,
        record: Option<Arc<StoredComposition>>,
        source: BookCompositionSource,
        generation: u64,
        origin: Box<ProjectionOrigin>,
        receiver: mpsc::Receiver<Result<BookProjectionReply, String>>,
    },
    Accepted {
        scope: BookScopeKey,
        token: CompositionToken,
        record: Option<Arc<StoredComposition>>,
        layout: CompositionProjectionOutcome,
        source: BookCompositionSource,
        generation: u64,
        cause: ProjectionAdoptionCause,
    },
    Blocked {
        scope: BookScopeKey,
        token: CompositionToken,
        error: String,
    },
}

impl Clone for ViewerBookComposition {
    fn clone(&self) -> Self {
        match self {
            // A decision for this open/window is never copied into a sibling.
            Self::Ignored { .. } => Self::Automatic,
            Self::Automatic | Self::Preparing { .. } | Self::Projecting { .. } => Self::Automatic,
            Self::Accepted {
                scope,
                token,
                record,
                layout,
                source,
                generation,
                cause,
            } => Self::Accepted {
                scope: scope.clone(),
                token: *token,
                record: record.clone(),
                layout: layout.clone(),
                source: source.clone(),
                generation: *generation,
                cause: *cause,
            },
            Self::Blocked {
                scope,
                token,
                error,
            } => Self::Blocked {
                scope: scope.clone(),
                token: *token,
                error: error.clone(),
            },
        }
    }
}
impl std::fmt::Debug for ViewerBookComposition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ignored { scope, .. } => f.debug_tuple("Ignored").field(scope).finish(),
            Self::Automatic => f.write_str("Automatic"),
            Self::Preparing { scope, .. } => f.debug_tuple("Preparing").field(scope).finish(),
            Self::Projecting { scope, .. } => f.debug_tuple("Projecting").field(scope).finish(),
            Self::Accepted {
                scope,
                token,
                record,
                ..
            } => f
                .debug_tuple("Accepted")
                .field(scope)
                .field(token)
                .field(record)
                .finish(),
            Self::Blocked {
                scope,
                token,
                error,
            } => f
                .debug_tuple("Blocked")
                .field(scope)
                .field(token)
                .field(error)
                .finish(),
        }
    }
}
impl PartialEq for ViewerBookComposition {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Ignored {
                    scope: a,
                    generation: b,
                    ..
                },
                Self::Ignored {
                    scope: x,
                    generation: y,
                    ..
                },
            ) => (a, b) == (x, y),
            (Self::Automatic, Self::Automatic) => true,
            (
                Self::Accepted {
                    scope: a,
                    token: b,
                    record: c,
                    layout: d,
                    generation: e,
                    cause: f,
                    ..
                },
                Self::Accepted {
                    scope: x,
                    token: y,
                    record: z,
                    layout: u,
                    generation: v,
                    cause: w,
                    ..
                },
            ) => (a, b, c, d, e, f) == (x, y, z, u, v, w),
            (
                Self::Blocked {
                    scope: a,
                    token: b,
                    error: c,
                },
                Self::Blocked {
                    scope: x,
                    token: y,
                    error: z,
                },
            ) => (a, b, c) == (x, y, z),
            _ => false,
        }
    }
}

impl App {
    pub(crate) fn composition_hides_snapshot_target(
        &self,
        target: &crate::snapshot::SnapshotTarget,
    ) -> bool {
        let ViewerBookComposition::Accepted {
            scope,
            layout: CompositionProjectionOutcome::Composed(projection),
            ..
        } = &self.book_composition
        else {
            return false;
        };
        let (root, page) = match target {
            crate::snapshot::SnapshotTarget::PdfPage { pdf_path, page_num } => (
                pdf_path,
                crate::book_composition::CompositionPageRef::PdfPage {
                    page_num: *page_num,
                },
            ),
            crate::snapshot::SnapshotTarget::ZipImage {
                zip_path,
                entry_name,
            } => (
                zip_path,
                crate::book_composition::CompositionPageRef::ArchiveEntry {
                    entry_name: entry_name.clone(),
                },
            ),
            _ => return false,
        };
        let same_source = crate::folder_tree::path_eq(root, &scope.logical_root)
            || self
                .zip_nav
                .as_ref()
                .is_some_and(|nav| crate::folder_tree::path_eq(root, &nav.tree.zip_path));
        same_source
            && projection.resolved.page_status(&page)
                == crate::book_composition::PageStatus::HiddenByComposition
    }
    pub(crate) fn composition_hides_bookmark(
        &self,
        bookmark: &crate::book_bookmarks::BookBookmark,
    ) -> bool {
        let ViewerBookComposition::Accepted {
            scope,
            layout: CompositionProjectionOutcome::Composed(projection),
            ..
        } = &self.book_composition
        else {
            return false;
        };
        if !crate::folder_tree::path_eq(&scope.logical_root, &bookmark.container_path) {
            return false;
        }
        let container = crate::path_key::normalize_keep_drive(&bookmark.container_path);
        let identity = match &bookmark.page_identity {
            crate::book_bookmarks::PageIdentity::ArchiveEntry(entry_name) => {
                crate::book_resume_db::PageIdentity::Archive {
                    container,
                    entry_name: entry_name.clone(),
                }
            }
            crate::book_bookmarks::PageIdentity::PdfPage(page_num) => {
                crate::book_resume_db::PageIdentity::Document {
                    container,
                    page_num: *page_num as usize,
                }
            }
            crate::book_bookmarks::PageIdentity::RelativePath(_) => return false,
        };
        projection.resolve_position(&crate::book_resume_db::ReadingPosition {
            page: bookmark.page_index_hint,
            identity: Some(identity),
        }) == crate::book_composition::PageStatus::HiddenByComposition
    }
    // The pending request retains its old presentation until atomic adoption.
    // Keep that large origin on the heap, without a second state or owner.
    fn retained_composed_projection(&self) -> Option<&AcceptedCompositionProjection> {
        self.retained_composed_projection_input().map(Arc::as_ref)
    }

    /// Borrow the same accepted input allocation, including the retained refresh origin.
    /// Readers that keep a semantic input snapshot can share it without copying its maps.
    pub(crate) fn retained_composed_projection_input(
        &self,
    ) -> Option<&Arc<AcceptedCompositionProjection>> {
        match &self.book_composition {
            ViewerBookComposition::Accepted {
                layout: CompositionProjectionOutcome::Composed(projection),
                ..
            } => Some(projection),
            ViewerBookComposition::Preparing { origin, .. }
            | ViewerBookComposition::Projecting { origin, .. } => match origin.as_ref() {
                ProjectionOrigin::Refresh {
                    previous: Some(projection),
                    ..
                } => Some(projection),
                _ => None,
            },
            _ => None,
        }
    }
    fn retained_composed_projection_mut(
        state: &mut ViewerBookComposition,
    ) -> Option<&mut AcceptedCompositionProjection> {
        let projection = match state {
            ViewerBookComposition::Accepted {
                layout: CompositionProjectionOutcome::Composed(projection),
                ..
            } => projection,
            ViewerBookComposition::Preparing { origin, .. }
            | ViewerBookComposition::Projecting { origin, .. } => match origin.as_mut() {
                ProjectionOrigin::Refresh {
                    previous: Some(projection),
                    ..
                } => projection,
                _ => return None,
            },
            _ => return None,
        };
        Some(Arc::make_mut(projection))
    }

    fn merge_prepared_composed_rotation_inputs(
        &mut self,
        values: &[(String, crate::rotation_db::Rotation)],
    ) {
        let apply = |state: &mut ViewerBookComposition| {
            if let Some(projection) = Self::retained_composed_projection_mut(state) {
                let inputs = Arc::make_mut(&mut projection.prepared_rotations);
                for (key, rotation) in values {
                    if let Some(value) = inputs.get_mut(key) {
                        *value = *rotation;
                    }
                }
            }
        };
        apply(&mut self.book_composition);
        // An extracted snapshot temporarily parks its original book in this same
        // viewer owner. Actual edits to a shared page must survive its return.
        if let Some(snapshot) = &mut self.snapshot {
            apply(&mut snapshot.saved_viewing_state.composition);
        }
    }

    pub(crate) fn update_prepared_composed_rotation(
        &mut self,
        index: usize,
        rotation: crate::rotation_db::Rotation,
    ) {
        if let Some(key) = self.rotation_key_for_idx(index) {
            self.merge_prepared_composed_rotation_inputs(&[(key, rotation)]);
        }
    }

    pub(crate) fn sync_prepared_composed_rotations_from_cache(&mut self) {
        let values = self
            .rotation_cache
            .iter()
            .filter_map(|(&index, &rotation)| Some((self.rotation_key_for_idx(index)?, rotation)))
            .collect::<Vec<_>>();
        self.merge_prepared_composed_rotation_inputs(&values);
    }

    pub(crate) fn reset_prepared_composed_rotations(&mut self) {
        let reset = |state: &mut ViewerBookComposition| {
            if let Some(projection) = Self::retained_composed_projection_mut(state) {
                for value in Arc::make_mut(&mut projection.prepared_rotations).values_mut() {
                    *value = crate::rotation_db::Rotation::None;
                }
            }
        };
        reset(&mut self.book_composition);
        if let Some(snapshot) = &mut self.snapshot {
            reset(&mut snapshot.saved_viewing_state.composition);
        }
    }

    /// Retain the accepted geometry while the usual projection worker refreshes
    /// invalidated rotations. A running worker checks the cache revision itself.
    pub(crate) fn refresh_composed_rotation_inputs(&mut self) {
        let ViewerBookComposition::Accepted {
            scope,
            generation,
            layout: CompositionProjectionOutcome::Composed(_),
            ..
        } = &self.book_composition
        else {
            return;
        };
        if *generation != self.items_generation {
            return;
        }
        let scope = scope.clone();
        let Some(service) = self.book_composition_service.as_ref() else {
            return;
        };
        let Some((_, domain)) = self.composition_scope_domain() else {
            return;
        };
        let receiver = service.prepare(scope.clone(), domain);
        let origin = self.composition_origin(&scope);
        self.book_composition = ViewerBookComposition::Preparing {
            scope,
            receiver,
            origin: Box::new(origin),
        };
    }

    pub(crate) fn prepared_composed_rotation(
        &self,
        index: usize,
    ) -> Option<crate::rotation_db::Rotation> {
        let projection = self.retained_composed_projection()?;
        let key = self.rotation_key_for_idx(index)?;
        projection.prepared_rotations.get(&key).copied()
    }

    #[cfg(test)]
    pub(crate) fn canonical_raw_book_page(&self, index: usize) -> usize {
        self.retained_composed_projection()
            .and_then(|projection| projection.canonical_raw_index_for_projected(index))
            .unwrap_or(index)
    }
    pub(crate) fn poll_and_remap_book_target(
        &mut self,
        ctx: &egui::Context,
        index: usize,
    ) -> Option<usize> {
        let generation = self.items_generation;
        let identity = self.items.get(index).and_then(|item| {
            crate::book_resume_db::PageIdentity::for_item(item, self.effective_folder().as_deref())
        });
        self.poll_book_composition_read(ctx);
        if generation == self.items_generation {
            return Some(index);
        }
        let identity = identity?;
        match self.resolve_current_book_position(&crate::book_resume_db::ReadingPosition {
            page: index,
            identity: Some(identity),
        }) {
            super::file_type_resume::PositionResolution::Restored(index) => Some(index),
            super::file_type_resume::PositionResolution::HiddenIdentity => {
                self.show_feedback_warning("このページは本の構成で非表示になっています".into());
                None
            }
            _ => {
                self.show_feedback_warning("このページは見つかりません".into());
                None
            }
        }
    }
    pub(crate) fn composed_book_has_cover(&self) -> bool {
        if let Some(projection) = self.retained_composed_projection() {
            return projection.cover_enabled;
        }
        match &self.book_composition {
            ViewerBookComposition::Accepted {
                record: Some(record),
                ..
            }
            | ViewerBookComposition::Projecting {
                record: Some(record),
                ..
            } => record.composition.cover_enabled,
            _ => false,
        }
    }

    fn pending_composition_trim_batch(&self) -> Option<crate::view_trim_db::ViewTrimWriteBatch> {
        if self.view_trim_db.is_none() {
            return None;
        }
        Some(self.pending_view_trim_transfer(true)?.batch)
    }
    pub(crate) fn install_book_composition_runtime(
        &mut self,
        service: crate::book_composition::BookCompositionService,
    ) {
        if let Some(handle) = self.remote_session_handle() {
            handle.install_book_composition_service(Some(service.clone()));
        }
        self.book_composition_service = Some(service);
    }

    pub(super) fn composition_scope_domain(&self) -> Option<(BookScopeKey, PageDomain)> {
        use super::book_materialization::{BookScope, ProjectionRecipe};
        let ProjectionRecipe::Book(book) = &self.projection_recipe else {
            return None;
        };
        let book = match (book, &self.zip_nav) {
            (BookScope::Archive { logical_root, .. }, Some(nav)) => BookScope::Archive {
                logical_root: logical_root.clone(),
                prefix: nav.current_raw().to_vec(),
            },
            _ => book.clone(),
        };
        super::book_materialization::composition_scope_domain(&book)
            .ok()
            .flatten()
    }

    pub(crate) fn composed_book_layout(
        &self,
    ) -> Option<&crate::book_composition::ResolvedComposition> {
        self.retained_composed_projection()
            .map(|projection| &projection.resolved)
    }

    pub(crate) fn composed_layout_token(&self) -> Option<(BookScopeKey, CompositionToken)> {
        self.retained_composed_projection()
            .map(|projection| (projection.scope.clone(), projection.token))
    }

    pub(crate) fn pairing_edit_availability(&self) -> crate::spread_shift::PairingEditAvailability {
        use crate::spread_shift::PairingEditAvailability as A;
        if self.extracted_result_surface().is_some() {
            return A::ExtractedResult;
        }
        let Some((scope, _)) = self.composition_scope_domain() else {
            return A::Automatic;
        };
        match &self.book_composition {
            ViewerBookComposition::Ignored { .. } => A::Automatic,
            ViewerBookComposition::Accepted {
                scope: accepted,
                layout,
                ..
            } if accepted == &scope => match layout {
                CompositionProjectionOutcome::Composed(_) => A::Composed,
                CompositionProjectionOutcome::Unreadable { .. } => A::Unreadable,
                _ => A::Automatic,
            },
            ViewerBookComposition::Projecting {
                record: Some(_), ..
            } => A::Composed,
            ViewerBookComposition::Blocked { .. }
            | ViewerBookComposition::Preparing { .. }
            | ViewerBookComposition::Projecting { .. } => A::Unreadable,
            _ => match self
                .book_composition_service
                .as_ref()
                .map(|service| service.snapshot())
            {
                Some(snapshot) if snapshot.status.is_err() => A::Unreadable,
                Some(snapshot) if snapshot.rows.contains_key(&scope.storage_key()) => A::Composed,
                _ => A::Automatic,
            },
        }
    }

    pub(crate) fn persist_fullscreen_view_mode(
        &mut self,
        mode: crate::settings::SpreadMode,
    ) -> Result<(), String> {
        let (scope, _) = self
            .composition_scope_domain()
            .ok_or("本が開かれていません")?;
        let service = self
            .book_composition_service
            .as_ref()
            .ok_or("本の構成を準備できません")?
            .clone();
        if !self.admit_book_append_followup_mutation() {
            return Err("本への追加を取り消しています".to_owned());
        }
        service.set_view_mode(scope, mode).map(drop)
    }

    pub(crate) fn persist_fullscreen_reading_flow(
        &mut self,
        flow: crate::settings::ReadingFlow,
    ) -> Result<(), String> {
        let (scope, _) = self
            .composition_scope_domain()
            .ok_or("本が開かれていません")?;
        let service = self
            .book_composition_service
            .as_ref()
            .ok_or("本の構成を準備できません")?
            .clone();
        if !self.admit_book_append_followup_mutation() {
            return Err("本への追加を取り消しています".to_owned());
        }
        service
            .set_view_flow(scope, self.spread_mode, flow)
            .map(drop)
    }

    pub(crate) fn begin_normal_book_reading(&mut self) {
        if let ViewerBookComposition::Accepted { cause, .. } = &mut self.book_composition {
            *cause = ProjectionAdoptionCause::Normal;
        }
    }

    pub(super) fn composition_source(&self) -> BookCompositionSource {
        if let Some(nav) = &self.zip_nav {
            return BookCompositionSource::Archive {
                tree: nav.tree.clone(),
                prefix: nav.current_raw().to_vec(),
                display_prefix: nav.current().to_vec(),
            };
        }
        let count = self.pdf_placeholder_count.or_else(|| {
            // Composed rows are no longer in physical page order. A fallback
            // extent must not shrink merely because the last displayed page moved.
            self.items
                .iter()
                .filter_map(|item| match item {
                    crate::grid_item::GridItem::PdfPage { page_num, .. } => page_num.checked_add(1),
                    _ => None,
                })
                .max()
        });
        let physical_source = self
            .items
            .iter()
            .find_map(|item| match item {
                crate::grid_item::GridItem::PdfPage { pdf_path, .. } => Some(pdf_path.clone()),
                _ => None,
            })
            .or_else(|| self.effective_folder());
        count
            .zip(physical_source)
            .map(|(count, physical_source)| BookCompositionSource::Document {
                count,
                metadata: self.image_metas.first().copied().flatten(),
                read_target: crate::pdf_loader::pinned_epub_target(&physical_source),
                physical_source,
            })
            .unwrap_or_default()
    }

    fn composition_origin(&self, scope: &BookScopeKey) -> ProjectionOrigin {
        if let ViewerBookComposition::Accepted {
            scope: old,
            layout,
            source,
            generation,
            ..
        } = &self.book_composition
            && old == scope
        {
            let previous = match layout {
                CompositionProjectionOutcome::Composed(layout) => Some(layout.clone()),
                _ => None,
            };
            let anchor = self
                .fullscreen_idx
                .and_then(|index| {
                    previous
                        .as_ref()
                        .and_then(|projection| projection.position_for_projected(index))
                        .and_then(|position| position.identity)
                })
                .or_else(|| {
                    self.fullscreen_idx
                        .and_then(|index| self.items.get(index))
                        .and_then(|item| {
                            crate::book_resume_db::PageIdentity::for_item(
                                item,
                                self.archive_source_override.as_deref(),
                            )
                        })
                });
            let source = if *generation == self.items_generation {
                source.clone()
            } else {
                self.composition_source()
            };
            return ProjectionOrigin::Refresh {
                source,
                previous,
                anchor,
                previous_order: self
                    .items
                    .iter()
                    .enumerate()
                    .filter_map(|(index, item)| {
                        crate::book_resume_db::PageIdentity::for_item(
                            item,
                            self.archive_source_override.as_deref(),
                        )
                        .map(|identity| (index, identity))
                    })
                    .collect::<Vec<_>>()
                    .into(),
            };
        }
        ProjectionOrigin::Fresh
    }

    pub(super) fn poll_book_composition_service(&mut self, ctx: &egui::Context) {
        self.poll_view_trim_books(ctx);
        // A save completion owns the sole shared-resume write. Publication can
        // precede its receipt; do not start any affected reload before harvesting it.
        if self.composition_editor_writes_pending() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return;
        }
        let Some(service) = self.book_composition_service.clone() else {
            return;
        };
        for error in service.drain_errors() {
            crate::logger::log(format!("book_composition: {error}"));
            self.show_feedback_warning(format!(
                "本の構成の保存データを処理できませんでした: {error}"
            ));
            ctx.request_repaint();
        }
        let changed = service.drain_changed_scope_keys();
        // Read-only visits never invalidate a sibling. G3 attaches Book reload to this exact set.
        #[cfg(windows)]
        {
            for id in self.book_composition_contexts_to_poll(&changed) {
                let _ = self.with_viewer_context(id, |app| {
                    if app.book_composition_permission.pending()
                        || ((app.book_composition.is_pending()
                            || app
                                .book_composition
                                .scope()
                                .is_some_and(|scope| changed.contains(&scope.storage_key())))
                            && app.extracted_result_surface().is_none())
                    {
                        app.poll_book_composition_read(ctx);
                    }
                });
            }
        }
        self.poll_book_composition_read(ctx);
    }

    pub(super) fn poll_book_composition_read(&mut self, ctx: &egui::Context) {
        if self.composition_editor_scope_write_pending(self.book_composition.scope()) {
            return;
        }
        self.poll_book_composition_projection(ctx);
        self.poll_book_presentation_permission(ctx);
        self.schedule_composition_wake(ctx);
    }

    #[cfg(test)]
    pub(crate) fn poll_book_composition_service_for_test(&mut self, ctx: &egui::Context) {
        self.poll_book_composition_service(ctx);
    }

    /// Publish the existing generation-owned Unsupported outcome once. Explicit
    /// book activation chooses an informational list ending; ordinary projection
    /// keeps its released warning. No separate notification latch is needed.
    pub(super) fn accept_unsupported_archive_composition(
        &mut self,
        logical_root: &std::path::Path,
        reason: String,
        notice: &str,
        kind: crate::feedback::FeedbackKind,
    ) {
        crate::logger::log(format!(
            "book_composition: unsupported archive level {}: {reason}",
            logical_root.display()
        ));
        if let Ok(scope) = BookScopeKey::archive(logical_root, &[]) {
            if self.retained_composed_projection().is_some() {
                super::spread_shift_owner::retire_spread_step(&mut self.spread_step);
            }
            let token = self
                .book_composition_service
                .as_ref()
                .map(|service| service.snapshot().token_for(&scope))
                .unwrap_or(CompositionToken {
                    service_epoch: 0,
                    publication_sequence: 0,
                });
            self.book_composition = ViewerBookComposition::Accepted {
                scope,
                token,
                record: None,
                layout: CompositionProjectionOutcome::Unsupported { reason },
                source: self.composition_source(),
                generation: self.items_generation,
                cause: ProjectionAdoptionCause::Normal,
            };
            self.spread_shift.availability =
                crate::spread_shift::PairingEditAvailability::Automatic;
        }
        self.show_feedback_result(notice.into(), kind);
    }

    fn poll_book_composition_projection(&mut self, ctx: &egui::Context) {
        if let super::book_materialization::ProjectionRecipe::Book(
            super::book_materialization::BookScope::Archive { logical_root, .. },
        ) = &self.projection_recipe
            && let Some(nav) = &self.zip_nav
            && let Err(reason) = BookScopeKey::archive(logical_root, nav.current_raw())
            && let Ok(scope) = BookScopeKey::archive(logical_root, &[])
        {
            // An unsafe structural prefix has no compositional persistence key.
            // Record the refusal against this viewer's source generation only;
            // do not read a parent record or manufacture a replacement key.
            let token = self
                .book_composition_service
                .as_ref()
                .map(|service| service.snapshot().token_for(&scope))
                .unwrap_or(CompositionToken {
                    service_epoch: 0,
                    publication_sequence: 0,
                });
            if !matches!(&self.book_composition, ViewerBookComposition::Accepted {
                scope: accepted, token: old, generation, layout: CompositionProjectionOutcome::Unsupported { .. }, ..
            } if accepted == &scope && *old == token && *generation == self.items_generation)
            {
                let logical_root = logical_root.clone();
                self.accept_unsupported_archive_composition(
                    &logical_root,
                    reason,
                    crate::book_composition::UNSUPPORTED_COMPOSITION_NOTICE,
                    crate::feedback::FeedbackKind::Warning,
                );
            }
            self.spread_shift.availability =
                crate::spread_shift::PairingEditAvailability::Automatic;
            return;
        }
        let Some((scope, domain)) = self.composition_scope_domain() else {
            self.book_composition = ViewerBookComposition::Automatic;
            self.spread_shift.availability = self.pairing_edit_availability();
            return;
        };
        if matches!(&self.book_composition, ViewerBookComposition::Ignored { scope:ignored, generation,.. } if ignored==&scope && *generation==self.items_generation)
        {
            return;
        }
        let Some(service) = self.book_composition_service.clone() else {
            return;
        };
        let token = service.snapshot().token_for(&scope);
        if matches!(
            self.book_composition,
            ViewerBookComposition::Projecting { .. }
        ) {
            // Hydration completes its independent resume read against the original
            // generation; a qualified open is retained by the permission owner.
            if self.sidecar_restore_active() {
                self.schedule_composition_wake(ctx);
                return;
            }
            let state = std::mem::take(&mut self.book_composition);
            let ViewerBookComposition::Projecting {
                scope: requested,
                token: requested_token,
                record,
                source,
                generation,
                origin,
                receiver,
            } = state
            else {
                unreachable!()
            };
            if requested != scope || generation != self.items_generation {
                // A new accepted source owns its own preparation; never apply old rows to it.
                self.book_composition = ViewerBookComposition::Automatic;
            } else if requested_token != token
                && !matches!(origin.as_ref(), ProjectionOrigin::IgnoreThisOpen { .. })
            {
                self.book_composition = ViewerBookComposition::Preparing {
                    scope: scope.clone(),
                    receiver: service.prepare(scope.clone(), domain.clone()),
                    origin,
                };
            } else {
                match receiver.try_recv() {
                    Ok(Ok(reply)) => {
                        reply
                            .trace
                            .event("projection_received", || scope.storage_key());
                        self.adopt_book_projection(
                            scope.clone(),
                            token,
                            record,
                            source,
                            *origin,
                            reply,
                            ctx,
                        );
                    }
                    Ok(Err(error)) => self.block_book_projection(scope.clone(), token, error),
                    Err(mpsc::TryRecvError::Empty) => {
                        self.book_composition = ViewerBookComposition::Projecting {
                            scope: requested,
                            token: requested_token,
                            record,
                            source,
                            generation,
                            origin,
                            receiver,
                        };
                    }
                    Err(mpsc::TryRecvError::Disconnected) => self.block_book_projection(
                        scope.clone(),
                        token,
                        "本の構成の準備処理が終了しました".into(),
                    ),
                }
                self.schedule_composition_wake(ctx);
                return;
            }
        }
        match &self.book_composition {
            ViewerBookComposition::Accepted {
                scope: accepted,
                token: old,
                generation,
                ..
            } if accepted == &scope && old == &token && *generation == self.items_generation => {
                return;
            }
            ViewerBookComposition::Blocked {
                scope: accepted,
                token: old,
                ..
            } if accepted == &scope && old == &token => return,
            ViewerBookComposition::Preparing {
                scope: requested, ..
            } if requested == &scope => {}
            _ => {
                let origin = self.composition_origin(&scope);
                if let Some(snapshot) = service.current_candidate_snapshot()
                    && !snapshot.rows.contains_key(&scope.storage_key())
                {
                    self.begin_book_projection(
                        scope.clone(),
                        snapshot.token_for(&scope),
                        None,
                        origin,
                        ctx,
                    );
                    self.spread_shift.availability = self.pairing_edit_availability();
                    return;
                }
                self.book_composition = ViewerBookComposition::Preparing {
                    scope: scope.clone(),
                    receiver: service.prepare(scope.clone(), domain.clone()),
                    origin: Box::new(origin),
                };
            }
        }
        let ViewerBookComposition::Preparing { receiver, .. } = &self.book_composition else {
            return;
        };
        match receiver.try_recv() {
            Ok(reply) if reply.scope == scope => {
                reply
                    .trace
                    .event("prepare_received", || scope.storage_key());
                let ViewerBookComposition::Preparing { origin, .. } =
                    std::mem::take(&mut self.book_composition)
                else {
                    unreachable!()
                };
                // Publication may have advanced after Prepare replied and its change
                // notification may already have been drained. Compare at adoption,
                // including absent/blocked records and at-rest viewers. Keep the new
                // read in Preparing so the owning context remains eligible for polling.
                if reply.token != service.snapshot().token_for(&scope) {
                    self.book_composition = ViewerBookComposition::Preparing {
                        receiver: service.prepare(scope.clone(), domain),
                        scope,
                        origin,
                    };
                } else {
                    match reply.status {
                        Ok(record) => self.begin_book_projection(
                            scope,
                            reply.token,
                            record.map(Arc::new),
                            *origin,
                            ctx,
                        ),
                        Err(error) => {
                            // Store-wide errors are notified once by the service drain above.
                            // A scope/domain rejection is local to this read and still needs notice.
                            if service.snapshot().status.is_ok() {
                                crate::logger::log(format!(
                                    "book_composition: read failed: {error}"
                                ));
                                self.show_feedback_warning(format!(
                                    "本の構成を読み込めませんでした: {error}"
                                ));
                            }
                            self.book_composition = ViewerBookComposition::Blocked {
                                scope,
                                token: reply.token,
                                error,
                            };
                        }
                    }
                    ctx.request_repaint();
                }
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                let error = "構成読込workerが終了しました".to_owned();
                crate::logger::log(format!("book_composition: {error}"));
                self.show_feedback_error(error.clone());
                self.book_composition = ViewerBookComposition::Blocked {
                    scope,
                    token,
                    error,
                };
                ctx.request_repaint();
            }
            Ok(_) => self.book_composition = ViewerBookComposition::Automatic,
        }
        // Match the existing worker-pending delayed repaint contract, outside the
        // grid tail. A dedicated/parked viewer must wake ROOT, which owns the
        // process service drain, even when its own viewport is idle or not drawn.
        self.spread_shift.availability = self.pairing_edit_availability();
        self.schedule_composition_wake(ctx);
    }

    fn schedule_composition_wake(&self, ctx: &egui::Context) {
        if self.book_composition.is_pending() || self.book_composition_permission.pending() {
            ctx.request_repaint_after_for(
                std::time::Duration::from_millis(50),
                egui::ViewportId::ROOT,
            );
        }
    }

    fn block_book_projection(
        &mut self,
        scope: BookScopeKey,
        token: CompositionToken,
        error: String,
    ) {
        crate::logger::log(format!(
            "book_composition: projection failed {}: {error}",
            scope.storage_key()
        ));
        self.show_feedback_warning(format!("本の構成を準備できませんでした: {error}"));
        self.book_composition = ViewerBookComposition::Blocked {
            scope,
            token,
            error,
        };
        self.spread_shift.availability = crate::spread_shift::PairingEditAvailability::Unreadable;
    }

    pub(super) fn begin_book_projection(
        &mut self,
        scope: BookScopeKey,
        token: CompositionToken,
        record: Option<Arc<StoredComposition>>,
        origin: ProjectionOrigin,
        ctx: &egui::Context,
    ) {
        let source = match &origin {
            ProjectionOrigin::IgnoreThisOpen { source } => source.clone(),
            ProjectionOrigin::Refresh { source, .. } => source.clone(),
            ProjectionOrigin::Fresh => self.composition_source(),
        };
        let restores_automatic = record.is_none()
            && matches!(
                &origin,
                ProjectionOrigin::Refresh {
                    previous: Some(_),
                    ..
                }
            );
        if record.is_none()
            && !restores_automatic
            && !matches!(origin, ProjectionOrigin::IgnoreThisOpen { .. })
        {
            self.book_composition = ViewerBookComposition::Accepted {
                scope,
                token,
                record,
                layout: CompositionProjectionOutcome::Automatic,
                source,
                generation: self.items_generation,
                cause: ProjectionAdoptionCause::Normal,
            };
            self.spread_shift.availability = self.pairing_edit_availability();
            return;
        }
        let policy = self.settings.file_type_visibility.clone();
        let placement = self.settings.grid_display_order.clone();
        let available_edits = super::page_edit_snapshot::PageEditAvailability::for_app(self);
        let source_for_worker = source.clone();
        let worker_scope = scope.clone();
        let worker_record = record.clone();
        let worker_origin = origin.clone();
        let data_dir = crate::data_dir::get();
        let rotation_db_path = self.rotation_db.as_ref().and_then(|db| db.file_path());
        let rotation_invalidation_revision = self.rotation_cache.invalidation_revision();
        let follow_document_direction = self.settings.follow_document_reading_direction;
        let document_password = self.pdf_open_password(&scope.logical_root);
        let pending_trim = self.pending_composition_trim_batch();
        // Submit through the existing FIFO before starting projection work.
        // Superseded workers must not write older edits after newer requests.
        let trim_receipt = pending_trim
            .as_ref()
            .filter(|_| origin.replaces_rows(record.is_some()))
            .and_then(|batch| {
                self.book_composition_service
                    .as_ref()
                    .map(|service| service.save_view_trim(batch.clone()))
            });
        if trim_receipt.is_some()
            && let Some(batch) = &pending_trim
        {
            self.publish_saved_view_trim(
                batch
                    .book
                    .as_ref()
                    .map(|(key, fallback, state)| (key.as_path(), fallback.as_deref(), *state)),
                batch
                    .pages
                    .iter()
                    .map(|(key, value)| (key.as_str(), Some(*value))),
                false,
            );
        }
        #[cfg(test)]
        let epoch_scope = crate::page_edit_write_epoch::TestEpochScope::capture();
        let (sender, receiver) = mpsc::channel();
        let trace = crate::book_composition::CompositionTrace::start("projection_send", || {
            scope.storage_key()
        });
        let spawn = std::thread::Builder::new()
            .name("book-composition-projection".into())
            .spawn(move || {
                #[cfg(test)]
                let _epoch_scope =
                    epoch_scope.map(crate::page_edit_write_epoch::TestEpochScope::enter);
                let _perf = crate::book_composition::CompositionPerf::start("projection_worker");
                let mut result = prepare_book_projection(
                    &worker_scope,
                    token,
                    worker_record.as_deref(),
                    &source_for_worker,
                    &worker_origin,
                    &placement,
                    policy,
                    available_edits,
                    &data_dir,
                    rotation_db_path.as_deref(),
                    rotation_invalidation_revision,
                    pending_trim,
                    trim_receipt,
                    follow_document_direction,
                    document_password.as_deref(),
                );
                trace.event("projection_end", || worker_scope.storage_key());
                if let Ok(reply) = &mut result {
                    reply.trace = trace;
                }
                // The existing ROOT pending-wake contract collects this completion without input.
                let _ = sender.send(result);
            });
        if let Err(error) = spawn {
            self.block_book_projection(scope, token, error.to_string());
            return;
        }
        self.book_composition = ViewerBookComposition::Projecting {
            scope,
            token,
            record,
            source,
            generation: self.items_generation,
            origin: Box::new(origin),
            receiver,
        };
        self.spread_shift.availability = crate::spread_shift::PairingEditAvailability::Unreadable;
        self.schedule_composition_wake(ctx);
    }

    fn adopt_book_projection(
        &mut self,
        scope: BookScopeKey,
        token: CompositionToken,
        record: Option<Arc<StoredComposition>>,
        source: BookCompositionSource,
        origin: ProjectionOrigin,
        reply: BookProjectionReply,
        ctx: &egui::Context,
    ) {
        // A worker saves pending trim by its stable page keys before filtering rows.
        // If another ordinary edit arrived meanwhile, prepare that newer batch
        // before adopting. A failed write leaves the original rows and dirty edits.
        let replaces_rows = origin.replaces_rows(matches!(
            &reply.rows.composition,
            CompositionProjectionOutcome::Composed(_)
        ));
        if replaces_rows {
            self.end_page_edit_tools_before_items_adoption("book_projection", &reply.rows.items);
        }
        if replaces_rows
            && (reply.rotation_invalidation_revision != self.rotation_cache.invalidation_revision()
                || reply.saved_trim != self.pending_composition_trim_batch()
                || reply.edits.as_ref().is_some_and(|prepared| {
                    !crate::page_edit_write_epoch::PAGE_EDIT_WRITES.accepts(prepared.stamp)
                }))
        {
            self.begin_book_projection(scope, token, record, origin, ctx);
            return;
        }
        let super::book_materialization::MaterializedBookRows {
            items,
            metas,
            mut composition,
            page_identities,
        } = reply.rows;
        match &composition {
            CompositionProjectionOutcome::Unsupported { reason } => {
                crate::logger::log(format!(
                    "book_composition: unsupported source {}: {reason}",
                    scope.storage_key()
                ));
                self.show_feedback_warning(
                    crate::book_composition::UNSUPPORTED_COMPOSITION_NOTICE.into(),
                );
                if matches!(
                    &origin,
                    ProjectionOrigin::Refresh {
                        previous: Some(_),
                        ..
                    }
                ) {
                    super::spread_shift_owner::retire_spread_step(&mut self.spread_step);
                }
                // The existing source rows, selection and cache remain untouched.
                self.book_composition = ViewerBookComposition::Accepted {
                    scope,
                    token,
                    record,
                    layout: composition,
                    source,
                    generation: self.items_generation,
                    cause: ProjectionAdoptionCause::Normal,
                };
                self.spread_shift.availability = self.pairing_edit_availability();
                return;
            }
            CompositionProjectionOutcome::Unreadable { reason } => {
                self.block_book_projection(scope, token, reason.clone());
                return;
            }
            _ => {}
        }
        let recipe = self.projection_recipe.clone();
        let was_fullscreen = self.fullscreen_idx.is_some();
        let previous_mode = self.spread_mode;
        let landing = self
            .fullscreen_idx
            .and_then(|index| reply.refresh_landings.get(&index).copied())
            .unwrap_or(reply.landing);
        let refresh = matches!(origin, ProjectionOrigin::Refresh { .. });
        let removing = matches!(
            &origin,
            ProjectionOrigin::Refresh {
                previous: Some(_),
                ..
            }
        ) && matches!(composition, CompositionProjectionOutcome::Automatic);
        if !removing
            && matches!(composition, CompositionProjectionOutcome::Automatic)
            && !matches!(origin, ProjectionOrigin::IgnoreThisOpen { .. })
        {
            self.book_composition = ViewerBookComposition::Accepted {
                scope,
                token,
                record,
                layout: composition,
                source,
                generation: self.items_generation,
                cause: ProjectionAdoptionCause::Normal,
            };
            self.spread_shift.availability = self.pairing_edit_availability();
            return;
        }
        super::spread_shift_owner::retire_spread_step(&mut self.spread_step);
        if reply.saved_trim.is_some() {
            self.record_current_container_content_identity(
                crate::content_identity::ContentIdentityTrigger::Edit,
            );
            for index in &self.view_trim_dirty_page_overrides {
                self.record_content_identity_for_idx(
                    *index,
                    crate::content_identity::ContentIdentityTrigger::Edit,
                );
            }
            self.invalidate_smart_folder_resort_metadata();
        }
        let old_items = &self.items;
        let new_index = |index: usize| {
            let identity = crate::book_resume_db::PageIdentity::for_item(
                old_items.get(index)?,
                Some(&scope.logical_root),
            )?;
            match page_identities.resolve(&crate::book_resume_db::ReadingPosition {
                page: 0,
                identity: Some(identity),
            }) {
                super::file_type_resume::PositionResolution::Restored(index) => Some(index),
                _ => None,
            }
        };
        // A same-book projection is not a leave/save operation. Preserve pending
        // edits by identity and keep the install helper's flush path I/O-free.
        let pending_trim = std::mem::take(&mut self.view_trim_save_pending);
        let pending_trim = if reply.saved_trim.is_none() {
            pending_trim
        } else {
            Default::default()
        };
        let dirty_trim = std::mem::take(&mut self.view_trim_dirty_page_overrides)
            .into_iter()
            .filter(|_| reply.saved_trim.is_none())
            .filter_map(|old| Some((new_index(old)?, *self.view_trim_page_overrides.get(&old)?)))
            .collect::<Vec<_>>();
        let layers = std::mem::take(&mut self.local_adjust_page_layers)
            .into_iter()
            .filter_map(|(old, value)| Some((new_index(old)?, value)))
            .collect::<std::collections::HashMap<_, _>>();
        let selected_layers = std::mem::take(&mut self.local_adjust_selected_layers)
            .into_iter()
            .filter_map(|(old, value)| Some((new_index(old)?, value)))
            .collect();
        // Facet ratings are also index memos. They must belong to the new rows
        // before rebuilding the final navigation column and qualifying a target.
        let ratings = self
            .rating_cache
            .iter()
            .filter_map(|(&old, &value)| Some((new_index(old)?, value)))
            .collect();
        let mut rotations = reply.rotations;
        // The old memo is meaningful only for old identities, never for new slots.
        // This also preserves newer local rotations (including a reset to None).
        for (&old, &rotation) in self.rotation_cache.iter() {
            if let Some(index) = new_index(old) {
                rotations.insert(index, rotation);
            }
        }
        let selected = self.selected.and_then(new_index);
        let previous_generation = self.items_generation;
        self.prepare_origin_page_row_replacement();
        self.install_prepared_aggregate_items_with_page_edits(
            recipe,
            items,
            metas,
            page_identities,
            super::item_rows::RowPageEdits::Carry(Box::new(super::item_rows::CarriedPageEdits {
                projection: super::page_edit_snapshot::PageEditProjection {
                    local_adjust: layers
                        .iter()
                        .filter_map(|(&idx, doc)| (!doc.is_empty()).then_some(idx))
                        .collect(),
                    ..Default::default()
                },
                local_documents: layers,
                selected_layers,
            })),
        );
        // Replacement cancels the old generation's asynchronous reader as well.
        if let CompositionProjectionOutcome::Composed(projection) = &mut composition {
            let projection = Arc::make_mut(projection);
            projection.prepared_rotations = Arc::new(
                rotations
                    .iter()
                    .filter_map(|(&index, &rotation)| {
                        Some((self.rotation_key_for_idx(index)?, rotation))
                    })
                    .collect(),
            );
        }
        self.rotation_cache = rotations.into();
        self.rating_cache = ratings;
        if let Some(edits) = reply.edits {
            self.install_prepared_page_edits(edits);
        } else {
            self.schedule_row_page_edit_prepare(0, None);
        }
        self.move_grid_cursor(selected, super::GridCursorIntent::Automatic);
        self.carry_origin_page_projection(previous_generation);
        for (index, layers) in &self.local_adjust_page_layers {
            if layers.is_empty() {
                self.local_adjust_pages.remove(index);
            } else {
                self.local_adjust_pages.insert(*index);
            }
        }
        for (index, value) in dirty_trim {
            self.view_trim_page_overrides.insert(index, value);
            self.view_trim_dirty_page_overrides.insert(index);
        }
        self.view_trim_save_pending = pending_trim;
        self.spread_display_units_cache
            .clear_continuous_measurements();
        self.fs_continuous_fit_reference =
            crate::ui_fullscreen::ContinuousSpecifiedFitReference::Legacy;
        if let CompositionProjectionOutcome::Composed(projection) = &composition {
            self.reading_direction = match projection.resolved.direction {
                crate::book_composition::ReadingDirection::Ltr => {
                    crate::settings::ReadingDirection::Ltr
                }
                crate::book_composition::ReadingDirection::Rtl => {
                    crate::settings::ReadingDirection::Rtl
                }
            };
            if self.spread_mode.is_spread() {
                let has_cover = record
                    .as_ref()
                    .is_some_and(|record| record.composition.cover_enabled);
                self.spread_mode = match (self.reading_direction, has_cover) {
                    (crate::settings::ReadingDirection::Ltr, false) => {
                        crate::settings::SpreadMode::Ltr
                    }
                    (crate::settings::ReadingDirection::Ltr, true) => {
                        crate::settings::SpreadMode::LtrCover
                    }
                    (crate::settings::ReadingDirection::Rtl, false) => {
                        crate::settings::SpreadMode::Rtl
                    }
                    (crate::settings::ReadingDirection::Rtl, true) => {
                        crate::settings::SpreadMode::RtlCover
                    }
                };
            } else {
                self.spread_mode = self
                    .spread_mode
                    .with_reading_direction(self.reading_direction);
            }
        } else {
            self.retire_book_permission_after_projection(
                &scope,
                previous_generation,
                self.items_generation,
            );
        }
        self.book_composition = if matches!(origin, ProjectionOrigin::IgnoreThisOpen { .. }) {
            ViewerBookComposition::Ignored {
                scope,
                _source: source,
                generation: self.items_generation,
            }
        } else {
            ViewerBookComposition::Accepted {
                scope,
                token,
                record,
                layout: composition,
                source,
                generation: self.items_generation,
                cause: if refresh {
                    ProjectionAdoptionCause::ProjectionRefresh
                } else {
                    ProjectionAdoptionCause::Normal
                },
            }
        };
        self.spread_shift.availability = self.pairing_edit_availability();
        if removing {
            let defaults = super::SpreadRestoreDefaults::for_book(&self.settings);
            let preferences = reply
                .automatic_preferences
                .unwrap_or(AutomaticBookPreferences {
                    stored: Default::default(),
                    document_direction: None,
                });
            let stored = preferences.stored;
            let resolved = stored.resolve_reading(
                defaults.spread_mode,
                defaults.reading_direction,
                self.settings.follow_document_reading_direction,
                preferences.document_direction,
            );
            let mode = resolved.mode;
            self.reading_direction = resolved.direction;
            self.reading_flow = stored.flow.unwrap_or(defaults.reading_flow);
            self.spread_mode = if mode == crate::settings::SpreadMode::Vertical {
                self.reading_flow = crate::settings::ReadingFlow::Vertical;
                crate::settings::SpreadMode::Single
            } else {
                mode
            };
            self.start_composition_removed_shift_restore(self.frame_counter.wrapping_add(1));
        }
        if was_fullscreen {
            self.fullscreen_idx = landing;
        }
        // This is source adoption, not a filter-change navigation event. Do not
        // capture/reconcile rating endpoints against the old numeric facet column.
        self.rebuild_visible_indices_impl(
            true,
            false,
            if was_fullscreen {
                super::VisibleSelectionPolicy::RatingMembership
            } else {
                super::VisibleSelectionPolicy::General
            },
        );
        // Permission demand must see the accepted rows, rotations, binding and
        // facet/navigation column together; no numeric continuation runs between.
        if let Some(projection) = self.retained_composed_projection().cloned() {
            self.remap_after_book_projection(
                &projection,
                previous_generation,
                self.items_generation,
                &reply.refresh_landings,
            );
        }
        if was_fullscreen {
            if let Some(index) = landing {
                self.fullscreen_idx = Some(index);
                self.move_grid_cursor(Some(index), super::GridCursorIntent::Automatic);
            } else if !self.has_book_projection_open_continuation() {
                self.close_fullscreen();
            }
            if self.spread_mode != previous_mode {
                self.request_fs_initial_placement_after_composition_change();
            }
        }
        ctx.request_repaint();
    }

    #[cfg(test)]
    pub(crate) fn install_composition_for_test(
        &mut self,
        projection: Arc<AcceptedCompositionProjection>,
    ) {
        self.book_composition = ViewerBookComposition::Accepted {
            scope: projection.scope.clone(),
            token: projection.token,
            record: None,
            layout: CompositionProjectionOutcome::Composed(projection),
            source: BookCompositionSource::Unavailable,
            generation: self.items_generation,
            cause: ProjectionAdoptionCause::Normal,
        };
        self.spread_shift.availability = crate::spread_shift::PairingEditAvailability::Composed;
    }

    pub(crate) fn resolve_current_book_position(
        &self,
        position: &crate::book_resume_db::ReadingPosition,
    ) -> super::file_type_resume::PositionResolution {
        use super::file_type_resume::PositionResolution as R;
        match &self.book_composition {
            ViewerBookComposition::Accepted {
                layout: CompositionProjectionOutcome::Composed(projection),
                ..
            } => match projection.resolve_position(position) {
                crate::book_composition::PageStatus::Visible { item_index } => {
                    R::Restored(item_index)
                }
                crate::book_composition::PageStatus::HiddenByComposition
                | crate::book_composition::PageStatus::ExcludedByPolicy
                | crate::book_composition::PageStatus::FilteredOut => R::HiddenIdentity,
                _ => R::InvalidRaw,
            },
            _ => self.page_identity_index.resolve(position),
        }
    }
}
impl ViewerBookComposition {
    pub(crate) fn is_pending(&self) -> bool {
        matches!(self, Self::Preparing { .. } | Self::Projecting { .. })
    }
    pub(crate) fn scope(&self) -> Option<&BookScopeKey> {
        match self {
            Self::Automatic => None,
            Self::Ignored { scope, .. }
            | Self::Preparing { scope, .. }
            | Self::Projecting { scope, .. }
            | Self::Accepted { scope, .. }
            | Self::Blocked { scope, .. } => Some(scope),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_book_projection(
    scope: &BookScopeKey,
    token: CompositionToken,
    record: Option<&StoredComposition>,
    source: &BookCompositionSource,
    origin: &ProjectionOrigin,
    placement: &crate::settings::GridDisplayOrder,
    policy: crate::file_type_visibility::FileTypeVisibility,
    available_edits: super::page_edit_snapshot::PageEditAvailability,
    data_dir: &std::path::Path,
    rotation_db_path: Option<&std::path::Path>,
    rotation_invalidation_revision: u64,
    pending_trim: Option<crate::view_trim_db::ViewTrimWriteBatch>,
    trim_receipt: Option<mpsc::Receiver<Result<(), String>>>,
    follow_document_direction: bool,
    document_password: Option<&str>,
) -> Result<BookProjectionReply, String> {
    use super::book_materialization::*;
    let composition = record.map(|record| &record.composition);
    let rows = match source {
        BookCompositionSource::Archive {
            tree,
            prefix,
            display_prefix,
        } => {
            let displayed = tree.raw_source().project(&policy);
            let row_prefix = if composition.is_some() {
                prefix
            } else {
                display_prefix
            };
            let rows = materialize_archive_level(
                &displayed,
                row_prefix,
                super::BOOK_READING_PAGE_ORDER,
                Some(placement),
            );
            project_archive_composition(
                tree,
                &scope.logical_root,
                prefix,
                rows,
                super::BOOK_READING_PAGE_ORDER,
                Some(placement),
                policy,
                token,
                composition,
            )
        }
        BookCompositionSource::Document {
            count,
            metadata,
            physical_source,
            ..
        } => {
            let (mtime, size) = metadata.unwrap_or_default();
            let (items, metas, _) = materialize_cached_document_rows(
                physical_source,
                *count,
                mtime,
                size.max(0) as u64,
            );
            let rows = if policy.allows_physical_file(&scope.logical_root) {
                (items, metas)
            } else {
                (vec![], vec![])
            };
            project_document_composition(
                &scope.logical_root,
                *count,
                rows,
                policy,
                token,
                composition,
            )
        }
        BookCompositionSource::Unavailable => return Err("本のページ一覧を準備できません".into()),
    }
    .map_err(|error| error.to_string())?;
    let find = |identity: &crate::book_resume_db::PageIdentity| match &rows.composition {
        CompositionProjectionOutcome::Composed(projection) => {
            match projection.resolve_position(&crate::book_resume_db::ReadingPosition {
                page: 0,
                identity: Some(identity.clone()),
            }) {
                crate::book_composition::PageStatus::Visible { item_index } => Some(item_index),
                _ => None,
            }
        }
        _ => match rows
            .page_identities
            .resolve(&crate::book_resume_db::ReadingPosition {
                page: 0,
                identity: Some(identity.clone()),
            }) {
            super::file_type_resume::PositionResolution::Restored(index) => Some(index),
            _ => None,
        },
    };
    let first_page = || match &rows.composition {
        CompositionProjectionOutcome::Composed(projection) => projection
            .resolved
            .visible_pages
            .first()
            .map(|page| page.item_index),
        _ => rows.items.iter().position(|item| {
            matches!(
                item,
                crate::grid_item::GridItem::ZipImage { .. }
                    | crate::grid_item::GridItem::PdfPage { .. }
            )
        }),
    };
    let landing = match origin {
        ProjectionOrigin::Fresh | ProjectionOrigin::IgnoreThisOpen { .. } => first_page(),
        ProjectionOrigin::Refresh {
            anchor,
            previous_order,
            ..
        } => anchor
            .as_ref()
            .and_then(find)
            .or_else(|| {
                let anchor = anchor.as_ref()?;
                let position = previous_order.iter().position(|(_, old)| old == anchor)?;
                previous_order
                    .iter()
                    .skip(position + 1)
                    .chain(previous_order[..position].iter().rev())
                    .find_map(|(_, identity)| find(identity))
            })
            .or_else(first_page),
    };
    // Prepare all old identity landings off-thread. Adoption selects the latest
    // context anchor in O(1), so a legitimate navigation during preparation is
    // not undone by the earlier captured anchor.
    let mut refresh_landings = std::collections::HashMap::new();
    if let ProjectionOrigin::Refresh { previous_order, .. } = origin {
        let old = previous_order;
        let resolved = old
            .iter()
            .map(|(_, identity)| find(identity))
            .collect::<Vec<_>>();
        let mut next = vec![None; old.len()];
        let mut following = None;
        for index in (0..old.len()).rev() {
            next[index] = following;
            following = resolved[index].or(following);
        }
        let mut preceding = None;
        for (index, (item_index, _)) in old.iter().enumerate() {
            refresh_landings.insert(
                *item_index,
                resolved[index]
                    .or(next[index])
                    .or(preceding)
                    .or_else(first_page),
            );
            preceding = resolved[index].or(preceding);
        }
    }
    let is_replacement = origin.replaces_rows(matches!(
        &rows.composition,
        CompositionProjectionOutcome::Composed(_)
    ));
    let saved_trim = if is_replacement { pending_trim } else { None };
    if saved_trim.is_some() {
        trim_receipt
            .ok_or("余白の保存を開始できませんでした")?
            .recv()
            .map_err(|error| error.to_string())??;
    }
    let edits = if is_replacement {
        super::page_edit_snapshot::PageEditSnapshot::load_and_project_stable(
            &rows.items,
            available_edits,
            &std::sync::atomic::AtomicBool::new(false),
        )?
    } else {
        None
    };
    // Read durable rotation inputs on this same worker and in the new rows' domain.
    // Known in-session values are rebased by identity at adoption, so a rotation
    // made while this worker runs cannot be overwritten by its earlier read.
    let rotation_keys = rows
        .items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            Some((index, crate::edit_source::page_key_for_grid_item(item)?))
        })
        .collect::<Vec<_>>();
    let loaded_rotations = if is_replacement {
        if let Some(path) = rotation_db_path {
            let db = crate::rotation_db::RotationDb::open_readonly_at(path)
                .map_err(|error| format!("本の回転入力を読み込めませんでした: {error}"))?;
            db.get_many(rotation_keys.iter().map(|(_, key)| key.as_str()))
        } else {
            Default::default()
        }
    } else {
        Default::default()
    };
    let rotations = rotation_keys
        .into_iter()
        .map(|(index, key)| {
            (
                index,
                loaded_rotations
                    .get(&key)
                    .copied()
                    .unwrap_or(crate::rotation_db::Rotation::None),
            )
        })
        .collect();
    let automatic_preferences = if composition.is_none() && is_replacement {
        let segments = match source {
            BookCompositionSource::Archive { display_prefix, .. } => display_prefix.as_slice(),
            _ => &[],
        };
        let key = crate::spread_db::container_key_with_fallback(&scope.logical_root, segments);
        let stored =
            crate::spread_db::SpreadDb::open_existing_read_only_at(&data_dir.join("spread.db"))
                .map_err(|error| error.to_string())?
                .map(|db| db.get_state_with_fallback(&key.exact, key.fallback.as_deref()))
                .unwrap_or_default();
        let document_direction = if stored.needs_document_direction(follow_document_direction) {
            match source {
                BookCompositionSource::Document {
                    read_target: Some(read),
                    ..
                } => read.epub_direction,
                BookCompositionSource::Document {
                    physical_source, ..
                } => {
                    let read = crate::pdf_loader::resolve_read_target(physical_source)
                        .map_err(|error| error.to_string())?;
                    crate::pdf_loader::enumerate_pages_with_read_target(
                        physical_source,
                        &read,
                        document_password,
                        None,
                        crate::pdf_loader::EnumerateOptions {
                            want_direction: true,
                        },
                    )
                    .map_err(|error| error.to_string())?
                    .direction
                }
                _ => None,
            }
        } else {
            None
        };
        Some(AutomaticBookPreferences {
            stored,
            document_direction,
        })
    } else {
        None
    };
    Ok(BookProjectionReply {
        trace: crate::book_composition::CompositionTrace::default(),
        rows,
        landing,
        rotations,
        rotation_invalidation_revision,
        edits,
        automatic_preferences,
        refresh_landings,
        saved_trim,
    })
}
#[cfg(test)]
#[path = "page_edit_composition_tests.rs"]
mod page_edit_composition_tests;
#[cfg(test)]
#[path = "spread_step_projection_tests.rs"]
mod spread_step_projection_tests;
#[cfg(all(test, windows))]
#[path = "view_trim_multi_window_tests.rs"]
mod view_trim_multi_window_tests;
