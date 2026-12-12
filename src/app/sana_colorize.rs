//! Shared Sana admission, context-local finishing, and value-only scheduling.
use std::cell::Cell;
use std::sync::OnceLock;
use std::time::Instant;

use super::*;
use crate::ai::sana_colorize::service::{
    Admission, AiColorizeTicket, ClosedReason, DisplayPriority, Priority, SanaColorizeService,
    SubscriptionPriority, SuspensionReason, TicketState, Waker, next_display_generation,
};
use crate::ai::sana_colorize::{AiColorizeResult, input::SanaInput};
use crate::final_composite::{
    AiColorizeAvailability, AiColorizeAvailabilityKind, AiColorizeOutcome, AiColorizeStage,
    AiColorizeWait, SanaInputSource,
};

pub(super) type SanaInputHandle = Option<Arc<SanaInput>>;

/// One generation for an ordered display unit, owned by its context's cache.
#[derive(Default)]
pub(super) struct AiColorizeDisplayUnitPriority {
    items_generation: u64,
    pages: Vec<usize>,
    generation: u64,
}

impl AiColorizeDisplayUnitPriority {
    fn commit(&mut self, items_generation: u64, pages: &[usize]) -> u64 {
        if self.generation == 0 || self.items_generation != items_generation || self.pages != pages
        {
            self.items_generation = items_generation;
            self.pages.clear();
            self.pages.extend_from_slice(pages);
            self.generation = next_display_generation();
        }
        self.generation
    }

    fn priority_for(&self, items_generation: u64, idx: usize) -> Option<DisplayPriority> {
        (self.generation != 0 && self.items_generation == items_generation)
            .then(|| self.pages.iter().position(|&page| page == idx))
            .flatten()
            .map(|rank| DisplayPriority {
                generation: self.generation,
                rank,
            })
    }
}

/// Called only at a finish worker boundary with perf enabled. Display is the
/// mounted context's actual visible unit, independently of producer admission.
pub(super) fn ai_colorize_finish_fields(
    owner: Option<&SubscriptionPriority>,
    idx: usize,
    display: bool,
    elapsed_ms: f64,
    pixels: usize,
) -> Vec<(&'static str, serde_json::Value)> {
    let mut fields = owner.map_or_else(Vec::new, SubscriptionPriority::perf_fields);
    fields.retain(|(name, _)| !matches!(*name, "idx" | "display"));
    fields.extend([
        ("idx", idx.into()),
        ("display", display.into()),
        ("display_at", "finish_start".into()),
        ("ms", elapsed_ms.into()),
        ("pixels", pixels.into()),
    ]);
    fields
}

#[cfg(test)]
thread_local! {
    static AI_COLORIZE_PARAMS_HASH_CALLS: Cell<usize> = const { Cell::new(0) };
    static AI_COLORIZE_DIRECTML_UNAVAILABLE_OVERRIDE: Cell<Option<bool>> = const { Cell::new(None) };
    static AI_COLORIZE_PRIORITY_FULL_SCANS: Cell<usize> = const { Cell::new(0) };
    static AI_COLORIZE_PRIORITY_LOOKUPS: std::cell::RefCell<Option<Vec<(usize, Option<DisplayPriority>, Option<DisplayPriority>)>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(super) fn record_ai_colorize_params_hash_for_test() {
    AI_COLORIZE_PARAMS_HASH_CALLS.with(|calls| calls.set(calls.get() + 1));
}

#[cfg(test)]
pub(crate) fn with_ai_colorize_directml_available_for_test<T>(run: impl FnOnce() -> T) -> T {
    struct Restore(Option<bool>);
    impl Drop for Restore {
        fn drop(&mut self) {
            AI_COLORIZE_DIRECTML_UNAVAILABLE_OVERRIDE.with(|value| value.set(self.0));
        }
    }
    let _restore =
        Restore(AI_COLORIZE_DIRECTML_UNAVAILABLE_OVERRIDE.with(|value| value.replace(Some(false))));
    run()
}

mod fade;
pub(crate) use fade::{AiColorizeFade, AiColorizeLastPaint};
mod materials;
pub(super) use materials::same_ai_colorize_result;
mod prefetch;

#[derive(Clone, Default)]
pub(crate) enum EntryAiColorize {
    #[default]
    NotApplicable,
    Applied(Arc<AiColorizeResult>),
    Pending {
        ticket: AiColorizeTicket,
        base: Arc<egui::ColorImage>,
        last_drawn: Cell<Option<(egui::ViewportId, u64)>>,
        last_paint: Cell<Option<AiColorizeLastPaint>>,
        display_requested_at: Cell<Option<Instant>>,
        wait_reasons: Cell<FinishWaitReasons>,
    },
    Skipped(AiColorizeAvailability),
    Failed {
        reason: String,
        /// One notice per failure entry in its owning viewer cache.
        notified: Cell<bool>,
    },
}

#[derive(Clone, Copy, Default)]
pub(crate) struct FinishWaitReasons {
    legacy_pending: bool,
    page_turn: bool,
    admission: bool,
}

/// Per-call measurements, never retained as scheduler state.
#[derive(Default)]
struct FinishScanCounts {
    entries: usize,
    key_checks: usize,
    started: usize,
}

impl From<AiColorizeOutcome> for EntryAiColorize {
    fn from(outcome: AiColorizeOutcome) -> Self {
        match outcome {
            AiColorizeOutcome::NotApplicable => Self::NotApplicable,
            AiColorizeOutcome::Applied(result) => Self::Applied(result),
            AiColorizeOutcome::Pending { ticket, base } => Self::Pending {
                ticket,
                base,
                last_drawn: Cell::new(None),
                last_paint: Cell::new(None),
                display_requested_at: Cell::new(None),
                wait_reasons: Cell::default(),
            },
            AiColorizeOutcome::Skipped(reason) => Self::Skipped(reason),
            AiColorizeOutcome::Failed(reason) => Self::Failed {
                reason,
                notified: Cell::new(false),
            },
        }
    }
}

/// Immutable handoff to the edit worker. Presentation Cells stay on the UI side.
#[derive(Clone)]
pub(super) struct EntryAiColorizeSnapshot {
    outcome: AiColorizeOutcome,
    last_drawn: Option<(egui::ViewportId, u64)>,
    last_paint: Option<AiColorizeLastPaint>,
    display_requested_at: Option<Instant>,
    wait_reasons: FinishWaitReasons,
    failure_notified: bool,
}

impl Default for EntryAiColorizeSnapshot {
    fn default() -> Self {
        EntryAiColorize::NotApplicable.snapshot()
    }
}

impl EntryAiColorize {
    pub(crate) fn is_terminal(&self) -> bool {
        !matches!(self, Self::Pending { .. })
    }

    fn priority(&self) -> Option<SubscriptionPriority> {
        match self {
            Self::Pending { ticket, .. } => Some(ticket.priority().clone()),
            _ => None,
        }
    }

    pub(super) fn snapshot(&self) -> EntryAiColorizeSnapshot {
        let (outcome, last_drawn, last_paint, display_requested_at, wait_reasons) = match self {
            Self::NotApplicable => (
                AiColorizeOutcome::NotApplicable,
                None,
                None,
                None,
                FinishWaitReasons::default(),
            ),
            Self::Applied(result) => (
                AiColorizeOutcome::Applied(result.clone()),
                None,
                None,
                None,
                FinishWaitReasons::default(),
            ),
            Self::Skipped(reason) => (
                AiColorizeOutcome::Skipped(reason.clone()),
                None,
                None,
                None,
                FinishWaitReasons::default(),
            ),
            Self::Failed { reason, .. } => (
                AiColorizeOutcome::Failed(reason.clone()),
                None,
                None,
                None,
                FinishWaitReasons::default(),
            ),
            Self::Pending {
                ticket,
                base,
                last_drawn,
                last_paint,
                display_requested_at,
                wait_reasons,
            } => (
                AiColorizeOutcome::Pending {
                    ticket: ticket.clone(),
                    base: base.clone(),
                },
                last_drawn.get(),
                last_paint.get(),
                display_requested_at.get(),
                wait_reasons.get(),
            ),
        };
        EntryAiColorizeSnapshot {
            outcome,
            last_drawn,
            last_paint,
            display_requested_at,
            wait_reasons,
            failure_notified: matches!(self, Self::Failed { notified, .. } if notified.get()),
        }
    }
}

impl EntryAiColorizeSnapshot {
    pub(super) fn outcome(&self) -> &AiColorizeOutcome {
        &self.outcome
    }

    pub(super) fn is_terminal(&self) -> bool {
        !matches!(self.outcome, AiColorizeOutcome::Pending { .. })
    }

    pub(super) fn priority(&self) -> Option<SubscriptionPriority> {
        match &self.outcome {
            AiColorizeOutcome::Pending { ticket, .. } => Some(ticket.priority().clone()),
            _ => None,
        }
    }
}

impl From<EntryAiColorizeSnapshot> for EntryAiColorize {
    fn from(snapshot: EntryAiColorizeSnapshot) -> Self {
        let entry = Self::from(snapshot.outcome);
        if let Self::Pending {
            last_drawn,
            last_paint,
            display_requested_at,
            wait_reasons,
            ..
        } = &entry
        {
            last_drawn.set(snapshot.last_drawn);
            last_paint.set(snapshot.last_paint);
            display_requested_at.set(snapshot.display_requested_at);
            wait_reasons.set(snapshot.wait_reasons);
        } else if let Self::Failed { notified, .. } = &entry {
            notified.set(snapshot.failure_notified);
        }
        entry
    }
}

#[derive(Clone)]
pub(super) struct FinishTag {
    pub(super) base_ptr: Arc<egui::ColorImage>,
}

#[derive(Default)]
pub(super) struct SanaColorizeApp {
    service: OnceLock<Result<Arc<SanaColorizeService>, String>>,
    notified_stopped: bool,
    // Same ROOT output-frame identity used by ordinary speculative admission.
    finish_started_frame: Option<u64>,
}

impl SanaColorizeApp {
    pub(super) fn service(&self) -> Option<&Arc<SanaColorizeService>> {
        self.service.get().and_then(|result| result.as_ref().ok())
    }

    #[cfg(test)]
    pub(crate) fn install_service_for_test(&self, service: Arc<SanaColorizeService>) -> bool {
        self.service.set(Ok(service)).is_ok()
    }
}

fn derive_admission(
    mode: crate::settings::AiFeatureMode,
    installation: &crate::sana_colorize_addon::InstallationState,
    directml_unavailable: bool,
    remote: bool,
    current: &Admission,
) -> Admission {
    // Worker/provider termination is process-lifetime, even when a UI frame
    // was computed just before the worker published its final transition.
    if matches!(
        current,
        Admission::Closed(
            ClosedReason::DirectMlUnavailable(_)
                | ClosedReason::WorkerStopped
                | ClosedReason::Shutdown
        )
    ) {
        return current.clone();
    }
    if directml_unavailable {
        return Admission::Closed(ClosedReason::DirectMlUnavailable(
            "DirectML の対象 GPU がありません".into(),
        ));
    }
    if mode != crate::settings::AiFeatureMode::HighQuality {
        return Admission::Closed(ClosedReason::ModeRestricted);
    }
    use crate::sana_colorize_addon::InstallationState as I;
    match installation {
        I::Checking => Admission::Closed(ClosedReason::Checking),
        I::Missing => Admission::Closed(ClosedReason::NotInstalled),
        I::RemovalPending => Admission::Closed(ClosedReason::RemovalPending),
        I::Installed(_) if remote => Admission::Suspended(SuspensionReason::Remote),
        I::Installed(models) => Admission::Accepting(models.root().to_owned()),
    }
}

fn directml_unavailable_for_admission() -> bool {
    #[cfg(test)]
    if let Some(unavailable) = AI_COLORIZE_DIRECTML_UNAVAILABLE_OVERRIDE.with(Cell::get) {
        return unavailable;
    }
    matches!(
        crate::ai::runtime::directml::directml_adapter_display(),
        crate::ai::runtime::directml::AdapterDisplayState::Unavailable
    )
}

impl App {
    #[cfg(test)]
    pub(crate) fn install_ai_colorize_service_for_draw_test(
        &mut self,
        service: Arc<SanaColorizeService>,
    ) {
        assert!(self.sana_colorize.service.set(Ok(service)).is_ok());
    }

    pub(crate) fn ai_colorize_display_pending(&self, idx: usize) -> bool {
        self.ai_colorize_entry_candidates(idx)
            .into_iter()
            .flatten()
            .find(|(_, entry)| entry.complete)
            .is_some_and(|(_, entry)| matches!(entry.ai_colorize, EntryAiColorize::Pending { .. }))
    }

    /// Shared applicability for paint/status observers; admission remains service-owned.
    pub(crate) fn ai_colorize_applies_to_page(&self, idx: usize) -> bool {
        let params = self.effective_params(idx);
        !self.post_filter_bypassed
            && params.colorize.is_enabled()
            && params.colorize.method == crate::colorize::ColorizeMethod::Ai
            && !self.fs_entry_is_animated(idx)
    }

    /// The AI-colorize paint/status observers share promotion's bounded lookup.
    /// Validate against each entry's original input dimensions, not a thumbnail.
    pub(in crate::app) fn ai_colorize_entry_candidates(
        &self,
        idx: usize,
    ) -> [Option<(FinalCompositeKey, &FinalCompositeEntry)>; 2] {
        if !self.ai_colorize_applies_to_page(idx) {
            return [None; 2];
        }
        let params = self.effective_params(idx);
        let edit_key = self.current_edit_result_key(idx);
        let params_hash = self.final_composite_params_hash(params);
        let mut candidates = [None; 2];
        for bg in 0..=u8::from(self.fs_transparent_bg_mode == 1) {
            let key = FinalCompositeKey {
                edit_key,
                params_hash,
                bg,
            };
            if let Some(entry) = self.final_composite_cache.get(&key)
                && self
                    .final_ai_key_for_pixels(edit_key, entry.source_size, params)
                    .map_or(0, |ai| ai.bg)
                    == bg
                && self.display_texture_matches_page(&entry.texture, idx)
            {
                candidates[usize::from(bg)] = Some((key, entry));
            }
        }
        candidates
    }

    pub(crate) fn ai_colorize_availability(&self) -> AiColorizeAvailability {
        match self.sana_colorize.service.get() {
            Some(Ok(service)) => {
                let (admission, revision) = service.admission_snapshot();
                AiColorizeAvailability::from_admission(&admission, revision)
            }
            Some(Err(_)) => AiColorizeAvailability {
                kind: AiColorizeAvailabilityKind::WorkerStopped,
                revision: 0,
            },
            None => AiColorizeAvailability {
                kind: AiColorizeAvailabilityKind::Checking,
                revision: 0,
            },
        }
    }

    pub(crate) fn reconcile_sana_colorize_service(&mut self, ctx: &egui::Context) {
        let service = self
            .sana_colorize
            .service
            .get_or_init(|| {
                SanaColorizeService::new(
                    &crate::data_dir::get(),
                    Arc::clone(&self.local_ai_activity),
                )
                .map(|service| {
                    let service = Arc::new(service);
                    if let Some(publisher) = &self.diagnostic_checkpoint {
                        service.install_diagnostic_checkpoint(publisher.clone());
                    }
                    service
                })
                .map_err(|error| {
                    let message = error.to_string();
                    crate::logger::log(format!("[AI colorize] worker start failed: {message}"));
                    message
                })
            })
            .as_ref()
            .ok()
            .cloned();
        if let Some(service) = service {
            let current = service.admission();
            let next = derive_admission(
                self.settings.ai_feature_mode,
                &self.sana_colorize_addon.snapshot().state,
                directml_unavailable_for_admission(),
                self.remote_session_blocks_local_control(),
                &current,
            );
            if current != next {
                service.set_admission(next);
            }
        }
        let _ = ctx; // Repaint belongs to ticket subscribers and addon polling.
    }

    pub(super) fn ai_colorize_stage(
        &self,
        params: &crate::adjustment::AdjustParams,
        input: SanaInputSource,
        ctx: Option<&egui::Context>,
        _display: bool,
    ) -> AiColorizeStage {
        if self.post_filter_bypassed
            || !params.colorize.is_enabled()
            || params.colorize.method != crate::colorize::ColorizeMethod::Ai
        {
            return AiColorizeStage::NotApplicable;
        }
        let availability = self.ai_colorize_availability();
        if availability.kind != AiColorizeAvailabilityKind::Ready {
            return AiColorizeStage::Skipped(availability);
        }
        let Some(service) = self.sana_colorize.service() else {
            return AiColorizeStage::Skipped(availability);
        };
        AiColorizeStage::Run {
            input,
            tags: params.colorize.ai_tags,
            mix: params.colorize.ai_mix,
            service: Arc::clone(service),
            wait: AiColorizeWait::NonBlocking {
                // bind_ai_colorize_wake supplies the context's generation and
                // reading rank before this plan can publish its subscription.
                priority: SubscriptionPriority::from(Priority::Background),
                waker: ctx.map(|ctx| Waker {
                    context: ctx.clone(),
                    viewport: self.page_turn_destination().viewport,
                }),
            },
        }
    }

    pub(super) fn bind_ai_colorize_wake(
        &self,
        plan: &mut FinalCompositePlan,
        ctx: &egui::Context,
        key: FinalCompositeKey,
    ) -> Option<SubscriptionPriority> {
        let priority = if let AiColorizeStage::Run {
            wait: AiColorizeWait::NonBlocking { priority, waker },
            ..
        } = &mut plan.ai_colorize
        {
            *waker = Some(Waker {
                context: ctx.clone(),
                viewport: self.page_turn_destination().viewport,
            });
            // This owner has no subscription yet. Initialize from the completed
            // unit without waking a worker or changing any existing subscriber.
            if let Some(display) = self.ai_colorize_committed_priority(key.edit_key.idx) {
                priority.set_display(display);
            }
            Some(priority.clone())
        } else if matches!(plan.ai_colorize, AiColorizeStage::Skipped(_))
            && crate::perf::is_enabled()
        {
            // Diagnostic lifetime only: no service subscription or queue binding.
            Some(SubscriptionPriority::diagnostic_owner())
        } else {
            // Finishing owns the original subscription, not a new request.
            matches!(plan.ai_colorize, AiColorizeStage::Finish { .. })
                .then(|| {
                    self.final_composite_cache
                        .get(&key)
                        .and_then(|entry| entry.ai_colorize.priority())
                })
                .flatten()
        };
        priority
    }

    pub(super) fn attach_ai_colorize_page_trace(
        &self,
        key: FinalCompositeKey,
        owner: &SubscriptionPriority,
    ) {
        if crate::perf::is_enabled() {
            owner.attach_page_trace(
                key.edit_key.idx,
                format!("{:?}", self.projected_viewer_context_id()),
                format!("{key:?}"),
                key.edit_key.items_generation,
                self.ai_colorize_display_unit_pages()
                    .contains(&key.edit_key.idx),
            );
        }
    }

    /// Publication, rather than producer completion, ends a successful page.
    /// Pending white/black output keeps the original trace for its later finish.
    pub(super) fn record_ai_colorize_page_complete(
        &self,
        key: FinalCompositeKey,
        owner: Option<&SubscriptionPriority>,
        outcome: &AiColorizeOutcome,
        texture: &egui::TextureHandle,
    ) {
        if !crate::perf::is_enabled() {
            return;
        }
        let Some(owner) = owner else {
            return;
        };
        // Diagnostics observes the display unit; it must never promote the
        // subscription or advance its scheduling order during adoption.
        if matches!(outcome, AiColorizeOutcome::Pending { .. }) {
            return;
        }
        let display = self
            .ai_colorize_display_unit_pages()
            .contains(&key.edit_key.idx);
        match outcome {
            AiColorizeOutcome::Applied(_) => {
                owner.record_adopted_texture(texture.id());
                owner.record_page_complete_for_display("applied", None, display);
            }
            AiColorizeOutcome::NotApplicable => {
                owner.record_page_complete_for_display("not_applicable", None, display)
            }
            AiColorizeOutcome::Skipped(availability) => {
                owner.record_page_complete_for_display(
                    "unavailable",
                    Some(&format!("{:?}", availability.kind)),
                    display,
                );
            }
            AiColorizeOutcome::Failed(reason) => {
                owner.record_page_complete_for_display("failed", Some(reason), display)
            }
            AiColorizeOutcome::Pending { .. } => {}
        }
    }

    fn ai_colorize_committed_priority(&self, idx: usize) -> Option<DisplayPriority> {
        self.final_composite_cache
            .ai_colorize_display_unit
            .borrow()
            .priority_for(self.items_generation, idx)
    }

    /// Individual reuse observes the completed unit; it never publishes priority.
    pub(super) fn sync_ai_colorize_page_priority(
        &self,
        idx: usize,
        _owner: &SubscriptionPriority,
    ) -> Priority {
        if self.ai_colorize_committed_priority(idx).is_some() {
            Priority::Display
        } else {
            Priority::Background
        }
    }

    /// The input-size bit makes a missing AfterAi input an invariant violation,
    /// rather than silently using tone/upscaled pixels for Sana.
    pub(super) fn sana_ready_input(
        &self,
        input: &SanaInputHandle,
        params: &crate::adjustment::AdjustParams,
    ) -> SanaInputSource {
        if params.colorize.method == crate::colorize::ColorizeMethod::Ai {
            SanaInputSource::Ready(input.clone().expect("AI result key requires a Sana input"))
        } else {
            SanaInputSource::FromEditInWorker
        }
    }

    pub(super) fn promote_ai_colorize_for_display(&mut self, key: FinalCompositeKey) {
        self.promote_ai_colorize_for_display_at(key, Instant::now());
    }

    fn promote_ai_colorize_for_display_at(&mut self, key: FinalCompositeKey, now: Instant) {
        self.notify_ai_colorize_display_outcome(key);
        let Some(entry) = self.final_composite_cache.get(&key) else {
            return;
        };
        #[cfg(test)]
        if let EntryAiColorize::Pending { ticket, .. } = &entry.ai_colorize {
            AI_COLORIZE_PRIORITY_LOOKUPS.with_borrow_mut(|records| {
                if let Some(records) = records {
                    records.push((
                        key.edit_key.idx,
                        self.ai_colorize_committed_priority(key.edit_key.idx),
                        ticket.priority().display_priority(),
                    ));
                }
            });
        }
        let EntryAiColorize::Pending {
            base,
            display_requested_at,
            ..
        } = &entry.ai_colorize
        else {
            return;
        };
        // Metrics and effect classification observe actual display membership;
        // only the completed-unit boundary may change scheduling priority.
        let display = self
            .ai_colorize_display_unit_pages()
            .contains(&key.edit_key.idx);
        if display {
            if display_requested_at.get().is_none() {
                display_requested_at.set(Some(now));
            }
        } else {
            display_requested_at.set(None);
        }
        if let Some(pending) = self.final_effect_pending.get_mut(&key)
            && pending
                .ai_colorize_finish
                .as_ref()
                .is_some_and(|tag| Arc::ptr_eq(&tag.base_ptr, base))
        {
            pending.origin.promote();
        }
    }

    /// Only completed presentation plans may publish a unit, before material lookup.
    pub(crate) fn commit_ai_colorize_display_unit_for_pages(&self, pages: &[usize]) {
        self.reconcile_ai_colorize_priorities_for_pages_at(pages, Instant::now());
    }

    #[cfg(test)]
    pub(crate) fn take_ai_colorize_priority_full_scans_for_test(&self) -> usize {
        AI_COLORIZE_PRIORITY_FULL_SCANS.with(|count| count.replace(0))
    }

    #[cfg(test)]
    pub(crate) fn begin_ai_colorize_priority_lookups_for_test(&self) {
        AI_COLORIZE_PRIORITY_LOOKUPS.with_borrow_mut(|records| *records = Some(Vec::new()));
    }

    #[cfg(test)]
    pub(crate) fn take_ai_colorize_priority_lookups_for_test(
        &self,
    ) -> Vec<(usize, Option<DisplayPriority>, Option<DisplayPriority>)> {
        AI_COLORIZE_PRIORITY_LOOKUPS.with_borrow_mut(|records| records.take().unwrap_or_default())
    }

    /// Only this context is synchronized; no params hashes or sibling caches are visited.
    #[cfg(test)]
    fn reconcile_ai_colorize_priorities_at(&self, now: Instant) {
        self.reconcile_ai_colorize_priorities_for_pages_at(
            &self.ai_colorize_display_unit_pages(),
            now,
        );
    }

    fn reconcile_ai_colorize_priorities_for_pages_at(&self, pages: &[usize], now: Instant) {
        #[cfg(test)]
        AI_COLORIZE_PRIORITY_FULL_SCANS.with(|count| count.set(count.get() + 1));
        let started = crate::perf::is_enabled().then(Instant::now);
        let (generation, new_unit) = {
            let mut unit = self
                .final_composite_cache
                .ai_colorize_display_unit
                .borrow_mut();
            let previous = unit.generation;
            let generation = unit.commit(self.items_generation, pages);
            (generation, generation != previous)
        };
        // This is the one completed-layout boundary, including cached pages.
        // A repaint of the same unit must not keep the shared model resident.
        if new_unit
            && !self.post_filter_bypassed
            && pages.iter().any(|&idx| {
                let params = self.effective_params(idx);
                params.colorize.is_enabled()
                    && params.colorize.method == crate::colorize::ColorizeMethod::Ai
                    && !self.fs_entry_is_animated(idx)
            })
            && self.ai_colorize_availability().kind == AiColorizeAvailabilityKind::Ready
            && let Some(service) = self.sana_colorize.service()
        {
            service.note_display_activity();
        }
        let mut changed = 0_usize;
        let mut updates = Vec::new();
        for (key, pending) in &self.final_effect_pending {
            if let Some(owner) = &pending.ai_colorize_priority {
                if let Some(rank) = pages.iter().position(|&idx| idx == key.edit_key.idx) {
                    updates.push((owner, Some(DisplayPriority { generation, rank })));
                } else {
                    updates.push((owner, None));
                }
            }
        }
        for (key, entry) in self.final_composite_cache.iter() {
            if let EntryAiColorize::Pending {
                ticket,
                display_requested_at,
                ..
            } = &entry.ai_colorize
            {
                let rank = pages.iter().position(|&idx| idx == key.edit_key.idx);
                if let Some(rank) = rank {
                    updates.push((
                        ticket.priority(),
                        Some(DisplayPriority { generation, rank }),
                    ));
                } else {
                    updates.push((ticket.priority(), None));
                }
                if rank.is_some() {
                    if display_requested_at.get().is_none() {
                        display_requested_at.set(Some(now));
                    }
                } else {
                    display_requested_at.set(None);
                }
            }
        }
        if let Some(service) = self.sana_colorize.service() {
            changed = service.set_subscription_priorities(&updates);
        } else {
            // No service exists, so these owners cannot be queued subscriptions.
            for (owner, display) in updates {
                changed += usize::from(if let Some(display) = display {
                    owner.set_display(display)
                } else {
                    owner.set(Priority::Background)
                });
            }
        }
        #[cfg(test)]
        AI_COLORIZE_PRIORITY_LOOKUPS.with_borrow_mut(|records| {
            // Observe per-page lookups after this completed plan's one atomic
            // publication; earlier preparation belongs to the previous plan.
            if let Some(records) = records {
                records.clear();
            }
        });
        if let Some(started) = started {
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            if changed > 0 || ms >= 2.0 {
                crate::perf::event(
                    "ai_colorize",
                    "priority_reconcile",
                    None,
                    self.input_seq,
                    &[
                        ("pending", self.final_effect_pending.len().into()),
                        ("entries", self.final_composite_cache.len().into()),
                        ("changed", changed.into()),
                        ("ms", ms.into()),
                    ],
                );
            }
        }
    }

    pub(super) fn notify_ai_colorize_display_outcome(&mut self, key: FinalCompositeKey) {
        let idx = key.edit_key.idx;
        if self.fullscreen_idx.is_none() || self.post_filter_bypassed {
            return;
        }
        let Some(entry) = self.final_composite_cache.get(&key) else {
            return;
        };
        // Ordinary Pending/Applied reuse must not do notification-only key checks.
        let message = match &entry.ai_colorize {
            EntryAiColorize::Failed { notified, .. } if !notified.get() => {
                "AI 着色に失敗しました。このページは AI 着色なしで表示します".to_owned()
            }
            EntryAiColorize::Skipped(availability) if !self.sana_colorize.notified_stopped => {
                match &availability.kind {
                    AiColorizeAvailabilityKind::WorkerStopped => {
                        "AI 着色が停止しました。mIV を再起動すると再び使えます".to_owned()
                    }
                    AiColorizeAvailabilityKind::DirectMlUnavailable(reason) => {
                        format!("AI 着色を使えません: {reason}")
                    }
                    _ => return,
                }
            }
            _ => return,
        };
        if !self.ai_colorize_applies_to_page(idx) {
            return;
        }
        let params = self.effective_params(idx);
        if key
            != self.final_composite_key_for_pixels(
                self.current_edit_result_key(idx),
                entry.source_size,
                params,
            )
            || !self.ai_colorize_display_unit_pages().contains(&idx)
        {
            return;
        }
        if let EntryAiColorize::Failed { notified, .. } = &entry.ai_colorize {
            notified.set(true);
        } else {
            self.sana_colorize.notified_stopped = true;
        }
        self.show_feedback_warning(message);
    }

    fn promote_ai_colorize_display_page(&mut self, idx: usize) {
        let keys = self
            .ai_colorize_entry_candidates(idx)
            .map(|candidate| candidate.map(|(key, _)| key));
        for key in keys.into_iter().flatten() {
            self.promote_ai_colorize_for_display(key);
        }
    }

    pub(super) fn ai_colorize_finish_matches(
        &self,
        key: FinalCompositeKey,
        tag: &FinishTag,
    ) -> bool {
        self.final_composite_cache.get(&key).is_some_and(|entry| {
            matches!(&entry.ai_colorize,
            EntryAiColorize::Pending { base, .. } if Arc::ptr_eq(base, &tag.base_ptr))
        })
    }

    pub(super) fn record_ai_colorize_finish_adopted(&self, key: FinalCompositeKey) {
        if !crate::perf::is_enabled() {
            return;
        }
        self.ai_colorize_completion_events(key, |kind, fields| {
            crate::perf::event("ai_colorize", kind, None, self.input_seq, fields);
        });
    }

    fn ai_colorize_completion_events(
        &self,
        key: FinalCompositeKey,
        emit: impl FnMut(&str, &[(&str, serde_json::Value)]),
    ) {
        self.ai_colorize_completion_events_at(key, Instant::now(), emit);
    }

    fn ai_colorize_completion_events_at(
        &self,
        key: FinalCompositeKey,
        now: Instant,
        mut emit: impl FnMut(&str, &[(&str, serde_json::Value)]),
    ) {
        let Some(entry) = self.final_composite_cache.get(&key) else {
            return;
        };
        let EntryAiColorize::Pending {
            ticket,
            display_requested_at,
            wait_reasons,
            ..
        } = &entry.ai_colorize
        else {
            return;
        };
        let reasons = wait_reasons.get();
        if let Some(started) = ticket.terminal_published_at() {
            let mut fields = vec![
                ("idx", key.edit_key.idx.into()),
                (
                    "ms",
                    (now.saturating_duration_since(started).as_secs_f64() * 1000.0).into(),
                ),
                ("legacy_pending", reasons.legacy_pending.into()),
                ("page_turn", reasons.page_turn.into()),
                ("admission_denied", reasons.admission.into()),
            ];
            if crate::perf::is_enabled() {
                fields.extend(ticket.priority().perf_fields());
            }
            emit("ready_to_finish", &fields);
        }
        if !self
            .ai_colorize_display_unit_pages()
            .contains(&key.edit_key.idx)
        {
            // This clock belongs only to display_wait measurement. Discard an
            // offscreen interval without changing the subscription or its order.
            display_requested_at.set(None);
        }
        if let Some(started) = display_requested_at.get() {
            let mut fields = vec![
                ("idx", key.edit_key.idx.into()),
                (
                    "ms",
                    (now.saturating_duration_since(started).as_secs_f64() * 1000.0).into(),
                ),
            ];
            if crate::perf::is_enabled() {
                fields.extend(ticket.priority().perf_fields());
            }
            emit("display_wait", &fields);
        }
    }

    /// Current display ownership, independent of which producer is polling.
    /// Only the mounted context's entries are observed or changed.
    pub(super) fn ai_colorize_display_unit_pages(&self) -> Vec<usize> {
        let Some(current) = self.fullscreen_idx else {
            return Vec::new();
        };
        if self.reading_flow.is_paged() {
            // Read the drawing owner's indexed composition, not the optional
            // animation/depth prefetch snapshot. Never rebuild navigation here.
            self.peek_spread_display_composition_for_anchor(current)
                .map(|composition| {
                    composition
                        .pages_in_reading_order()
                        .iter()
                        .map(|page| page.idx)
                        .collect()
                })
                .unwrap_or_else(|| vec![current])
        } else {
            let unit = self.final_composite_cache.ai_colorize_display_unit.borrow();
            if unit.generation != 0 && unit.items_generation == self.items_generation {
                return unit.pages.clone();
            }
            // Before the first complete layout there is no scheduling unit.
            // Retain the legacy membership observation for metrics/fade only.
            let drawn: Vec<_> = self
                .fullscreen_page_layout
                .displayed_pages()
                .filter(|page| {
                    page.transform
                        .hit_rect
                        .intersect(page.transform.viewport_rect)
                        .is_positive()
                })
                .collect();
            let mut pages: Vec<_> = drawn.iter().map(|page| page.transform.page_idx).collect();
            pages.dedup();
            if !pages.contains(&current) {
                pages.push(current);
            }
            pages
        }
    }

    /// Producer boundary only. Poll/receipt and parked-context observation never call this.
    pub(super) fn reconcile_ai_colorize_finishes(
        &mut self,
        ctx: &egui::Context,
        current: usize,
        prepare: Option<&HashSet<usize>>,
    ) {
        self.reconcile_ai_colorize_finishes_for_role(ctx, current, prepare, None);
    }

    pub(super) fn reconcile_ai_colorize_previous_finishes(
        &mut self,
        ctx: &egui::Context,
        current: usize,
        unit: &final_prepare_cpu::FinalPrepareUnit,
    ) {
        self.reconcile_ai_colorize_finishes_for_role(ctx, current, None, Some(unit));
    }

    fn reconcile_ai_colorize_finishes_for_role(
        &mut self,
        ctx: &egui::Context,
        current: usize,
        prepare: Option<&HashSet<usize>>,
        previous: Option<&final_prepare_cpu::FinalPrepareUnit>,
    ) -> FinishScanCounts {
        let scan_started = crate::perf::is_enabled().then(Instant::now);
        let mut counts = FinishScanCounts::default();
        self.prepare_final_demand_topologies();
        let metric_display_pages = self.ai_colorize_display_unit_pages();
        // Paged display bypasses speculative admission for both spread pages.
        // Continuous bands retain their ordinary admission except the anchor.
        let display_pages = if self.reading_flow.is_paged() {
            metric_display_pages.clone()
        } else {
            vec![current]
        };
        for &idx in &display_pages {
            self.promote_ai_colorize_display_page(idx);
        }
        let mut displayed_failures = Vec::new();
        let mut candidates: Vec<_> = self
            .final_composite_cache
            .iter()
            .filter_map(|(key, entry)| {
                counts.entries += 1;
                // Cached annotation/presentation paths may reuse final pixels
                // without promotion. Observe all visible failures independently
                // of the continuous anchor's producer/admission role.
                if matches!(
                    &entry.ai_colorize,
                    EntryAiColorize::Failed { notified, .. } if !notified.get()
                ) && metric_display_pages.contains(&key.edit_key.idx)
                {
                    displayed_failures.push(*key);
                }
                if !entry.complete {
                    return None;
                }
                let EntryAiColorize::Pending {
                    ticket,
                    display_requested_at,
                    ..
                } = &entry.ai_colorize
                else {
                    return None;
                };
                if !metric_display_pages.contains(&key.edit_key.idx) {
                    display_requested_at.set(None);
                }
                if !matches!(
                    ticket.state(),
                    TicketState::Ready(_) | TicketState::Failed(_)
                ) {
                    return None;
                }
                if self.final_effect_pending.contains_key(key) {
                    return None;
                }
                if previous
                    .is_some_and(|unit| !unit.pages.iter().any(|page| page.idx == key.edit_key.idx))
                {
                    return None;
                }
                counts.key_checks += 1;
                let params = self.effective_params(key.edit_key.idx);
                (*key
                    == self.final_composite_key_for_pixels(
                        self.current_edit_result_key(key.edit_key.idx),
                        entry.source_size,
                        params,
                    ))
                .then_some(*key)
            })
            .collect();
        for key in displayed_failures {
            self.notify_ai_colorize_display_outcome(key);
        }
        candidates.sort_by_key(|key| {
            (
                if display_pages.contains(&key.edit_key.idx) {
                    0
                } else if prepare.is_some_and(|p| p.contains(&key.edit_key.idx)) {
                    1
                } else {
                    2
                },
                key.edit_key.idx,
            )
        });
        let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
        for key in candidates {
            let idx = key.edit_key.idx;
            let display = display_pages.contains(&idx);
            let (state, base) = match &self.final_composite_cache[&key].ai_colorize {
                EntryAiColorize::Pending { ticket, base, .. } => (ticket.state(), base.clone()),
                _ => continue,
            };
            let result = match state {
                TicketState::Failed(reason) => {
                    if crate::perf::is_enabled()
                        && let EntryAiColorize::Pending { ticket, .. } =
                            &self.final_composite_cache[&key].ai_colorize
                    {
                        ticket
                            .priority()
                            .record_page_complete("failed", Some(&reason));
                    }
                    self.final_composite_cache
                        .get_mut(&key)
                        .unwrap()
                        .ai_colorize = AiColorizeOutcome::Failed(reason).into();
                    self.notify_ai_colorize_display_outcome(key);
                    continue;
                }
                TicketState::Ready(result) => result,
                _ => continue,
            };
            let page_turn = !self
                .final_prepare_work_admission(current)
                .admits_backlog_upload(
                    self.fs_navigation_rendition_target_pages(current)
                        .is_some_and(|pages| pages.contains(&idx)),
                );
            let legacy_busy = self
                .final_effect_pending
                .values()
                .any(|p| p.origin.is_legacy() && !p.cancel.load(Ordering::Relaxed));
            let frame_busy = self.sana_colorize.finish_started_frame == Some(frame);
            if page_turn || frame_busy || (!display && legacy_busy) {
                self.note_ai_colorize_finish_wait(key, legacy_busy, page_turn, frame_busy);
                if frame_busy {
                    ctx.request_repaint_of(self.page_turn_destination().viewport);
                }
                continue;
            }
            let params = self.effective_params(idx).clone();
            let entry = &self.final_composite_cache[&key];
            let source_size = entry.source_size;
            let ai_applied = entry.ai_applied;
            let plan = FinalCompositePlan {
                adjust_before_effect: None,
                smart_sharpen: 0,
                colorize: params.colorize.clone(),
                colorize_applicable_override: entry.colorize_applicability,
                ai_colorize: AiColorizeStage::Finish {
                    result,
                    mix: params.colorize.ai_mix,
                },
                creative_lut: self.resolved_creative_lut(&params),
                post_filter: params.post_filter,
            };
            let next_unit = self
                .d3_final_prepare_unit_at(current, crate::ui_fullscreen::FinalUnitPosition::Next)
                .filter(|unit| unit.pages.iter().any(|page| page.idx == idx));
            let previous_unit = self
                .d3_final_prepare_unit_at(
                    current,
                    crate::ui_fullscreen::FinalUnitPosition::Previous,
                )
                .filter(|unit| unit.pages.iter().any(|page| page.idx == idx));
            // Previous work starts only at the established Previous producer,
            // after its owning final-output boundary has admitted it.
            if !display && previous_unit.is_some() && previous.is_none() {
                continue;
            }
            if !display && next_unit.is_some() && !self.next_unit_current_presented() {
                self.note_ai_colorize_finish_wait(key, false, false, true);
                continue;
            }
            let started = if display {
                self.spawn_final_effect_job(
                    ctx,
                    key,
                    base.clone(),
                    source_size,
                    plan,
                    true,
                    false,
                    ai_applied,
                )
            } else if let Some(unit) = next_unit.or(previous_unit) {
                self.spawn_prepared_final_job(
                    ctx,
                    key,
                    base.clone(),
                    source_size,
                    plan,
                    ai_applied,
                    unit,
                    &mut false,
                )
            } else {
                let allow = should_prefetch_final_effect(
                    self.reading_flow.is_paged(),
                    &self.fs_vertical_cache_keep_set,
                    idx,
                    prepare.is_some_and(|set| set.contains(&idx)),
                    self.continuous_reading_loaded_texels(),
                    self.vram_pool_budget().fullscreen_watermarks().low_texels,
                );
                if allow == FinalEffectPrefetchAdmission::Allow {
                    self.spawn_final_effect_job(
                        ctx,
                        key,
                        base.clone(),
                        source_size,
                        plan,
                        true,
                        true,
                        ai_applied,
                    )
                } else {
                    false
                }
            };
            if started {
                counts.started += 1;
                self.final_effect_pending
                    .get_mut(&key)
                    .unwrap()
                    .ai_colorize_finish = Some(FinishTag { base_ptr: base });
                self.sana_colorize.finish_started_frame = Some(frame);
            } else {
                self.note_ai_colorize_finish_wait(key, false, false, true);
            }
        }
        if let Some(started) = scan_started {
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            // Same slow-frame gate as finish_update_perf; successful work is
            // also recorded so an ordinary finish has its scan cost attached.
            if ms > 8.0 || counts.started > 0 {
                crate::perf::event(
                    "ai_colorize",
                    "finish_scan",
                    None,
                    self.input_seq,
                    &[
                        ("entries", counts.entries.into()),
                        ("key_checks", counts.key_checks.into()),
                        ("started", counts.started.into()),
                        ("ms", ms.into()),
                    ],
                );
            }
        }
        counts
    }

    pub(super) fn note_ai_colorize_finish_wait(
        &self,
        key: FinalCompositeKey,
        legacy: bool,
        page_turn: bool,
        admission: bool,
    ) {
        if let Some(entry) = self.final_composite_cache.get(&key)
            && let EntryAiColorize::Pending { wait_reasons, .. } = &entry.ai_colorize
        {
            let mut reasons = wait_reasons.get();
            reasons.legacy_pending |= legacy;
            reasons.page_turn |= page_turn;
            reasons.admission |= admission;
            wait_reasons.set(reasons);
        }
    }
}

#[cfg(test)]
mod c1_tests;
#[cfg(test)]
mod lookup_tests;
#[cfg(test)]
mod metrics_tests;
#[cfg(test)]
mod tests;
