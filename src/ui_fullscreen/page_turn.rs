//! Paged presentation owns neither navigation nor producers. A prepared unit is submitted once.
use super::*;
use crate::settings::PageTurnAnimationStyle;
use crate::ui_helpers::CHECKER_TILE_PX;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

mod barrier;
mod binding;
pub(super) use binding::PageTurnUnitBinding;
use binding::{PageTurnLayoutBinding, same_page_turn_view};
mod cancel_diagnostics;
use mimageviewer_safe_log::{SafeFields, SafeValue};
#[cfg(test)]
mod clock_tests;
#[cfg(test)]
mod completion_placement_tests;
#[cfg(test)]
mod cover_tests;
#[cfg(test)]
mod coverage_lifecycle_tests;
#[cfg(test)]
mod crop_binding_tests;
#[cfg(all(test, windows))]
mod crop_order_tests;
#[cfg(test)]
mod display_mirror_1039_tests;
#[cfg(test)]
mod draw_submit_tests;
#[cfg(test)]
mod final_prepare_tests;
#[cfg(test)]
mod input_regression_tests;
#[cfg(all(test, windows))]
pub(crate) use input_regression_tests::SharedImmediateFrame;
#[cfg(test)]
mod landscape_tests;
#[cfg(test)]
mod layout_epoch_tests;
#[cfg(test)]
mod material_budget_tests;
#[cfg(all(test, windows))]
mod merge_master_tests;
#[cfg(all(test, windows))]
mod merge_tests;
#[cfg(test)]
mod nonfinal_tests;
#[cfg(test)]
mod page_edit_admission_tests;
#[cfg(all(test, windows))]
mod permission_service_regression_tests;
#[cfg(test)]
mod plain_folder_regression_tests;
#[cfg(test)]
mod prepare_boundary_tests;
#[cfg(test)]
mod resident_placement_tests;
#[cfg(test)]
mod roi_tests;
#[cfg(test)]
mod slide_tests;
#[cfg(test)]
mod slideshow_regression_tests;
#[cfg(test)]
mod spine_budget_tests;
#[cfg(test)]
mod wait_indicator_tests;
use barrier::{FlatCompletion, ResolvedPageTurnNavigation};

static NEXT_OPERATION_BATCH: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PresentationDestination {
    pub(crate) context: crate::app::ViewerContextId,
    pub(crate) window: Option<u64>,
    pub(crate) viewport: egui::ViewportId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ViewerOperationId {
    Key(crate::key_input::KeyOperationId),
    Pointer {
        batch: u64,
        source: egui::ViewportId,
        ordinal: u32,
    },
    Pad {
        batch: u64,
        ordinal: u32,
    },
    Slideshow(u64),
    /// Diagnostic identity at an accepted handler boundary with missing ingress.
    /// Also owns an already-resolved barrier continuation when no input fact exists;
    /// that command-local fact is never added to the input observation transaction.
    /// Never eligible to start an effect or invent a physical input edge.
    UnattributedNavigation(u64),
}

impl ViewerOperationId {
    pub(crate) fn log_text(self) -> mimageviewer_safe_log::SafeText {
        match self {
            Self::Key(id) => id.log_text(),
            Self::Pointer { batch, ordinal, .. } => {
                crate::safe_format!("Pointer({batch}, {ordinal})")
            }
            Self::Pad { batch, ordinal } => crate::safe_format!("Pad({batch}, {ordinal})"),
            Self::Slideshow(batch) => crate::safe_format!("Slideshow({batch})"),
            Self::UnattributedNavigation(batch) => {
                crate::safe_format!("UnattributedNavigation({batch})")
            }
        }
    }
}

pub(crate) fn next_operation_batch() -> u64 {
    NEXT_OPERATION_BATCH.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OperationPhase {
    Press,
    Repeat,
    Continuous,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ViewerOperationFact {
    pub(crate) destination: PresentationDestination,
    pub(crate) operation_id: ViewerOperationId,
    pub(crate) source: egui::ViewportId,
    pub(crate) phase: OperationPhase,
    pub(crate) cause: &'static str,
    pub(crate) diagnostic_input_seq: u64,
}

/// Raw pointer and focus-loss deliveries survive consumers and egui replay.
/// Passive hover creates no operation, and focus-loss is never a navigation candidate.
#[derive(Clone, Default)]
struct PointerTransaction {
    frame: u64,
    facts: Vec<(PointerDelivery, OperationPhase, &'static str)>,
}

#[derive(Clone, Copy, Default)]
enum PointerDelivery {
    #[default]
    Empty,
    Unrouted(ViewerOperationId),
    Routed(ViewerOperationId, PresentationDestination),
}

impl PointerDelivery {
    fn id(self) -> Option<ViewerOperationId> {
        match self {
            Self::Empty => None,
            Self::Unrouted(id) | Self::Routed(id, _) => Some(id),
        }
    }
    fn route(self, destination: PresentationDestination) -> Option<Self> {
        match self {
            Self::Empty => None,
            Self::Unrouted(id) => Some(Self::Routed(id, destination)),
            Self::Routed(_, original) if original != destination => None,
            already => Some(already),
        }
    }
}

#[derive(Clone, Default)]
struct PointerPresses {
    buttons: [PointerDelivery; 5],
    touches: Vec<((egui::TouchDeviceId, egui::TouchId), PointerDelivery)>,
}

fn observe_pointer_transaction(ctx: &egui::Context) {
    let viewport = ctx.viewport_id();
    let id = egui::Id::unique(("page_turn_pointer_transaction", viewport));
    let frame = ctx.cumulative_frame_nr();
    if ctx
        .data(|d| d.get_temp::<PointerTransaction>(id))
        .is_some_and(|t| t.frame == frame)
    {
        return;
    }
    let mut facts = Vec::new();
    let batch = next_operation_batch();
    let press_id = egui::Id::unique(("page_turn_pointer_presses", viewport));
    let mut presses = ctx
        .data(|d| d.get_temp::<PointerPresses>(press_id))
        .unwrap_or_default();
    ctx.input(|i| {
        for (ordinal, event) in i.raw.events.iter().enumerate() {
            let operation_id = ViewerOperationId::Pointer {
                batch,
                source: viewport,
                ordinal: ordinal as u32,
            };
            let delivery = PointerDelivery::Unrouted(operation_id);
            let fact = match event {
                egui::Event::PointerButton {
                    button, pressed, ..
                } => {
                    let slot = &mut presses.buttons[*button as usize];
                    if *pressed {
                        *slot = delivery;
                        Some((delivery, OperationPhase::Press, "pointer"))
                    } else {
                        // Click navigation occurs on release; it inherits the
                        // exact press delivery and cannot cancel as a new edge.
                        let original = *slot;
                        *slot = PointerDelivery::Empty;
                        original
                            .id()
                            .map(|_| (original, OperationPhase::Press, "pointer"))
                    }
                }
                egui::Event::PointerButtonReleased { button, .. } => {
                    // The physical sequence ended without a release position.
                    // Retire only its press delivery; it cannot authorize a
                    // click operation or be revived by a later positioned Up.
                    presses.buttons[*button as usize] = PointerDelivery::Empty;
                    None
                }
                egui::Event::MouseWheel { .. } => Some((delivery, OperationPhase::Press, "wheel")),
                egui::Event::WindowFocused(false) => {
                    Some((delivery, OperationPhase::Continuous, "focus_lost"))
                }
                egui::Event::PointerMoved(_) if i.pointer.any_down() => {
                    Some((delivery, OperationPhase::Continuous, "drag"))
                }
                egui::Event::Touch {
                    device_id,
                    id,
                    phase: egui::TouchPhase::Start,
                    ..
                } => {
                    presses
                        .touches
                        .retain(|(contact, _)| *contact != (*device_id, *id));
                    presses.touches.push(((*device_id, *id), delivery));
                    Some((delivery, OperationPhase::Press, "touch"))
                }
                egui::Event::Touch {
                    phase: egui::TouchPhase::Move,
                    ..
                } => Some((delivery, OperationPhase::Continuous, "drag")),
                egui::Event::Touch {
                    device_id,
                    id,
                    phase: egui::TouchPhase::End | egui::TouchPhase::Cancel,
                    ..
                } => {
                    let contact = presses
                        .touches
                        .iter()
                        .position(|(contact, _)| *contact == (*device_id, *id));
                    contact.and_then(|index| {
                        let (_, original) = presses.touches.remove(index);
                        matches!(
                            event,
                            egui::Event::Touch {
                                phase: egui::TouchPhase::End,
                                ..
                            }
                        )
                        .then_some((
                            original,
                            OperationPhase::Press,
                            "touch",
                        ))
                    })
                }
                _ => None,
            };
            if let Some(fact) = fact {
                if fact.2 != "focus_lost" && fact.0.id() == Some(operation_id) {
                    crate::key_input::trace_page_turn_operation_ingress(
                        || operation_id.log_text(),
                        viewport,
                        None,
                        match fact.1 {
                            OperationPhase::Press => "Press",
                            OperationPhase::Repeat => "Repeat",
                            OperationPhase::Continuous => "Continuous",
                        },
                        "pointer_raw_transaction",
                    );
                }
                if !facts
                    .iter()
                    .any(|(previous, _, _)| PointerDelivery::id(*previous) == fact.0.id())
                {
                    facts.push(fact);
                }
            }
        }
    });
    ctx.data_mut(|d| {
        d.insert_temp(id, PointerTransaction { frame, facts });
        d.insert_temp(press_id, presses);
    });
}

pub(crate) fn install(ctx: &egui::Context) {
    let id = egui::Id::unique("page_turn_pointer_tracking_installed");
    if ctx.data(|d| d.get_temp::<bool>(id)).unwrap_or(false) {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(id, true));
    ctx.add_plugin(SubmissionPlugin::default());
    ctx.on_begin_pass(
        "page_turn_pointer_tracking",
        Arc::new(|ctx| {
            if ctx
                .data(|d| d.get_temp::<bool>(egui::Id::unique("page_turn_input_enabled")))
                .unwrap_or(false)
            {
                observe_pointer_transaction(ctx);
            }
        }),
    );
}

#[derive(Clone)]
pub(super) struct PreparedPagedPage {
    pub(super) crop: Option<crate::export_crop::CropSettings>,
    pub(super) occurrence: SpreadPageOccurrence,
    pub(super) transform: DisplayedImageTransform,
    pub(super) resource: crate::gpu_lanczos::FullscreenPaintPayload,
    pub(super) painter: egui::Painter,
    pub(super) underlay: FsBgStyle,
    pub(super) live: bool,
    /// Normal spread layout's resolved spine and gutter, before texture paint rounding.
    pub(super) spine: Option<(f32, f32)>,
}

#[derive(Clone)]
pub(super) struct SubmittedUnitReceipt {
    destination: PresentationDestination,
    frame: u64,
    pass: u64,
    pages: ReceiptPages,
    accepted: AcceptanceEvidence,
    binding: SubmittedContentBinding,
    /// Projected motion frame (curl or slide), rather than canonical flat paint.
    pub(super) curl: bool,
}

/// Immutable evidence travels with the accepted paint, independently of cache
/// residency or a later change of presentation state. Ordinary OFF allocates no snapshot.
#[derive(Clone)]
enum SubmittedContentBinding {
    Ordinary,
    Presentation(PageTurnUnitBinding),
}

type ReceiptPage = (SpreadPageOccurrence, egui::TextureId, egui::TextureId, f32);
type FlatPageIdentity = (SpreadPageOccurrence, egui::TextureId, egui::TextureId);

#[derive(Clone, Copy)]
enum ReceiptPages {
    Single(ReceiptPage),
    Spread([ReceiptPage; 2]),
}

impl ReceiptPages {
    fn as_slice(&self) -> &[ReceiptPage] {
        match self {
            Self::Single(p) => std::slice::from_ref(p),
            Self::Spread(p) => p,
        }
    }
    fn as_mut_slice(&mut self) -> &mut [ReceiptPage] {
        match self {
            Self::Single(p) => std::slice::from_mut(p),
            Self::Spread(p) => p,
        }
    }
}

#[derive(Clone)]
enum AcceptanceEvidence {
    Immediate,
    Deferred(Arc<AtomicBool>),
}

impl AcceptanceEvidence {
    fn accept(&self) {
        if let Self::Deferred(accepted) = self {
            accepted.store(true, Ordering::Release);
        }
    }
    fn was_accepted(&self) -> bool {
        match self {
            Self::Immediate => true,
            Self::Deferred(accepted) => accepted.load(Ordering::Acquire),
        }
    }
}

impl SubmittedUnitReceipt {
    pub(super) fn has_presentation_binding(&self) -> bool {
        matches!(self.binding, SubmittedContentBinding::Presentation(_))
    }

    pub(super) fn content_matches(&self, app: &App) -> bool {
        let SubmittedContentBinding::Presentation(binding) = &self.binding else {
            return false;
        };
        binding.matches_current(app) && binding.prepared_matches_view(app)
    }

    fn capture_binding(&mut self, binding: PageTurnUnitBinding, pages: &[PreparedPagedPage]) {
        if binding.matches_prepared_occurrences(pages)
            && binding.content.len() == self.pages.as_slice().len()
            && pages.len() == self.pages.as_slice().len()
            && pages.iter().zip(self.pages.as_slice()).all(
                |(page, (occurrence, source, paint, _))| {
                    page.occurrence == *occurrence
                        && page.resource.source_texture_id() == *source
                        && page.resource.paint_texture_id() == *paint
                },
            )
        {
            self.binding = SubmittedContentBinding::Presentation(binding);
        }
    }

    pub(super) fn matches(
        &self,
        destination: PresentationDestination,
        frame: u64,
        sources: &FsNavigatorTextureSources,
    ) -> bool {
        self.frame == frame && self.matches_sources(destination, sources)
    }
    pub(super) fn matches_sources(
        &self,
        destination: PresentationDestination,
        sources: &FsNavigatorTextureSources,
    ) -> bool {
        self.matches_flat_pages(
            destination,
            sources.pages.iter().map(|page| {
                (
                    page.occurrence,
                    page.resource.source_texture_id(),
                    page.resource.paint_texture_id(),
                )
            }),
        )
    }

    /// Complete flat identity includes pages clipped out by pan. Output adoption,
    /// content binding and frame ownership are checked by the caller; curl's
    /// per-page visibility remains a separate question owned by its ledger.
    fn matches_flat_pages(
        &self,
        destination: PresentationDestination,
        pages: impl ExactSizeIterator<Item = FlatPageIdentity>,
    ) -> bool {
        !self.curl
            && self.destination == destination
            && self.pages.as_slice().len() == pages.len()
            && self.pages.as_slice().iter().zip(pages).all(
                |((actual, actual_source, actual_paint, _), (occurrence, source, paint))| {
                    occurrence == *actual && source == *actual_source && paint == *actual_paint
                },
            )
    }

    fn matches_flat_unit(&self, unit: &PaintedUnit) -> bool {
        matches!(&self.binding, SubmittedContentBinding::Presentation(binding) if *binding == unit.binding)
            && self.matches_flat_materials(unit)
    }

    fn matches_flat_materials(&self, unit: &PaintedUnit) -> bool {
        self.matches_flat_pages(
            unit.destination,
            unit.pages.iter().map(|page| {
                (
                    page.occurrence,
                    page.resource.source_texture_id(),
                    page.resource.paint_texture_id(),
                )
            }),
        )
    }
    pub(super) fn was_accepted(&self) -> bool {
        self.accepted.was_accepted()
    }
    pub(super) fn frame(&self) -> u64 {
        self.frame
    }
    pub(super) fn pass(&self) -> u64 {
        self.pass
    }
    pub(super) fn destination(&self) -> PresentationDestination {
        self.destination
    }
    pub(super) fn pages(&self) -> &[(SpreadPageOccurrence, egui::TextureId, egui::TextureId, f32)] {
        self.pages.as_slice()
    }
    #[cfg(test)]
    pub(super) fn accepted_ledger(&self) -> Option<Arc<AtomicBool>> {
        match &self.accepted {
            AcceptanceEvidence::Immediate => None,
            AcceptanceEvidence::Deferred(accepted) => Some(accepted.clone()),
        }
    }
    pub(super) fn rebind(
        &mut self,
        occurrences: &[SpreadPageOccurrence],
        current: impl FnOnce() -> Option<PageTurnUnitBinding>,
    ) {
        if !self
            .pages
            .as_slice()
            .iter()
            .map(|p| p.0)
            .eq(occurrences.iter().copied())
        {
            self.binding = match &self.binding {
                SubmittedContentBinding::Presentation(saved) => current()
                    .and_then(|current| saved.reanchored(current, occurrences))
                    .map_or(
                        SubmittedContentBinding::Ordinary,
                        SubmittedContentBinding::Presentation,
                    ),
                _ => SubmittedContentBinding::Ordinary,
            };
        }
        for (page, _, _, _) in self.pages.as_mut_slice() {
            if let Some(occurrence) = occurrences
                .iter()
                .find(|o| o.idx == page.idx && o.role == page.role)
            {
                *page = *occurrence;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SubmissionStatus {
    Offered,
    Started,
    Finished,
    Cancelled,
}

struct SubmissionTracker {
    fact: ViewerOperationFact,
    style: PageTurnAnimationStyle,
    ledger: Mutex<SubmissionLedger>,
}

struct SubmissionLedger {
    status: SubmissionStatus,
    motion: MotionClock,
    motion_frames: u64,
    last_motion_output_at: Option<Instant>,
    max_curl_gap: Duration,
    visible_pages: u8,
    canonical_visible: bool,
}

impl SubmissionTracker {
    fn new(fact: ViewerOperationFact, style: PageTurnAnimationStyle) -> Self {
        Self {
            fact,
            style,
            ledger: Mutex::new(SubmissionLedger {
                status: SubmissionStatus::Offered,
                motion: MotionClock::AwaitingAcceptedOutput,
                motion_frames: 0,
                last_motion_output_at: None,
                max_curl_gap: Duration::ZERO,
                visible_pages: 0,
                canonical_visible: false,
            }),
        }
    }
    #[cfg(test)]
    fn status(&self) -> SubmissionStatus {
        self.ledger.lock().unwrap_or_else(|p| p.into_inner()).status
    }
    fn end(&self) -> SubmissionStatus {
        let mut state = self.ledger.lock().unwrap_or_else(|p| p.into_inner());
        let previous = state.status;
        state.status = SubmissionStatus::Cancelled;
        previous
    }
    fn started_at(&self) -> Option<Instant> {
        let ledger = self.ledger.lock().unwrap_or_else(|p| p.into_inner());
        match (ledger.status, ledger.motion) {
            (SubmissionStatus::Started, MotionClock::Running { start_at }) => Some(start_at),
            _ => None,
        }
    }
}

#[derive(Clone)]
struct PendingSubmission {
    receipt: SubmittedUnitReceipt,
    event: Option<SubmissionEvent>,
}

#[derive(Clone)]
struct SubmissionEvent {
    tracker: Arc<SubmissionTracker>,
    fact: ViewerOperationFact,
    kind: SubmissionKind,
    accepted_at: Instant,
    projected_at: Instant,
    progress: f32,
    retained_bytes: u64,
    mesh_ms: f64,
    silhouette_visibility_ms: f64,
    tessellation_ms: f64,
    outer_mask_ms: f64,
    visible_pages: u8,
    proof: Option<SafeValue>,
}

#[derive(Clone, Copy)]
enum SubmissionKind {
    /// A projected motion frame, for both curl and slide.
    Curl,
    Canonical,
}

/// Finalizes after all UI widgets and egui end-pass work. Discarded projection
/// passes have leases but never become first-visible/start/finish evidence.
#[derive(Default)]
struct SubmissionPlugin {
    pending: std::collections::HashMap<egui::ViewportId, PendingSubmission>,
    output: Option<(egui::ViewportId, Option<PendingSubmission>, usize)>,
    // A deadline drops effect resources immediately. Only its diagnostic
    // completion receipt survives a discarded pass, until the next output.
    canonical: std::collections::HashMap<egui::ViewportId, PendingSubmission>,
}

/// Withhold only output adoption, leaving real input, drawing and replay intact.
/// A later real output must earn its own receipt; no old output is adopted later.
#[cfg(test)]
pub(super) fn hold_submission_acceptance_for_test(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    hold: bool,
) {
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::unique(("page_turn_hold_acceptance", viewport)),
            hold,
        );
    });
}

impl egui::Plugin for SubmissionPlugin {
    fn debug_name(&self) -> &'static str {
        "page_turn_submitted_output"
    }
    fn on_begin_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx();
        self.pending.remove(&ctx.viewport_id());
    }
    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx();
        let viewport = ctx.viewport_id();
        self.output = Some((
            viewport,
            self.pending.remove(&viewport),
            ctx.options(|o| o.max_passes.get()),
        ));
    }
    fn output_hook(&mut self, _ctx: &egui::Context, output: &mut egui::FullOutput) {
        let Some((viewport, pending, max_passes)) = self.output.take() else {
            return;
        };
        if output.platform_output.requested_discard()
            && output.platform_output.num_completed_passes < max_passes
        {
            if let Some(pending) = pending
                && matches!(
                    pending.event.as_ref().map(|e| e.kind),
                    Some(SubmissionKind::Canonical)
                )
            {
                self.canonical.insert(viewport, pending);
            }
            return;
        }
        let Some(mut pending) = pending else {
            if let Some(completion) = self.canonical.remove(&viewport) {
                cancel_pending_submission(completion, "canonical_submission_missing");
            }
            return;
        };
        if let Some(completion) = self.canonical.remove(&viewport) {
            if pending.event.is_none()
                && same_submitted_pages(&completion.receipt, &pending.receipt)
            {
                pending.event = completion.event;
            } else if !same_submitted_pages(&completion.receipt, &pending.receipt) {
                cancel_pending_submission(completion, "canonical_source_changed");
            }
        }
        #[cfg(test)]
        if _ctx.data(|data| {
            data.get_temp::<bool>(egui::Id::unique(("page_turn_hold_acceptance", viewport)))
        }) == Some(true)
        {
            return;
        }
        pending.receipt.accepted.accept();
        let Some(event) = pending.event else {
            return;
        };
        if !same_operation(&event.fact, &event.tracker.fact)
            || pending.receipt.destination != event.fact.destination
        {
            return;
        }
        let mut ledger = event
            .tracker
            .ledger
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        // Canonical events identify the complete unit, including clipped-out
        // pages. Visibility must come from the adopted receipt, which can be
        // newer than the event after a discarded pass. Curl keeps its stricter
        // projected-area/short-edge threshold.
        let visible_pages =
            match event.kind {
                SubmissionKind::Canonical => pending.receipt.pages().iter().enumerate().fold(
                    0,
                    |mask, (i, (_, _, _, area))| {
                        if *area > 0.0 {
                            mask | (event.visible_pages & (1 << i))
                        } else {
                            mask
                        }
                    },
                ),
                SubmissionKind::Curl => event.visible_pages,
            };
        let canonical_after_cancel = matches!(
            (event.kind, ledger.status),
            (SubmissionKind::Canonical, SubmissionStatus::Cancelled)
        );
        // Only the first accepted curl can publish the origin. A canceled or
        // retired operation's delayed hook cannot revive it. Each tracker is
        // created for one immutable operation/destination, never reused.
        let now = presentation_now();
        if matches!(event.kind, SubmissionKind::Curl)
            && matches!(
                ledger.status,
                SubmissionStatus::Offered | SubmissionStatus::Started
            )
        {
            if ledger.status == SubmissionStatus::Offered {
                ledger.motion = MotionClock::Running { start_at: now };
            }
            ledger.motion_frames += 1;
        }
        if ledger.status == SubmissionStatus::Started
            || matches!(event.kind, SubmissionKind::Curl)
                && ledger.status == SubmissionStatus::Offered
        {
            // Include the first canonical landing: one curl followed by a
            // duration-sized hitch must not report a zero maximum gap.
            if let Some(last) = ledger.last_motion_output_at {
                ledger.max_curl_gap = ledger.max_curl_gap.max(now.saturating_duration_since(last));
            }
            ledger.last_motion_output_at = Some(now);
        }
        let mut fields = Vec::new();
        if crate::perf::is_enabled() {
            fields.extend([
                (
                    "elapsed_ms",
                    crate::perf_value!(
                        (event
                            .projected_at
                            .saturating_duration_since(event.accepted_at)
                            .as_secs_f64()
                            * 1000.0)
                    ),
                ),
                ("progress", crate::perf_value!(event.progress)),
                ("motion_frames", crate::perf_value!(ledger.motion_frames)),
                (
                    "motion_max_gap_ms",
                    crate::perf_value!((ledger.max_curl_gap.as_secs_f64() * 1000.0)),
                ),
                ("retain_bytes", crate::perf_value!(event.retained_bytes)),
                ("mesh_cpu_ms", crate::perf_value!(event.mesh_ms)),
                (
                    "silhouette_visibility_cpu_ms",
                    crate::perf_value!(event.silhouette_visibility_ms),
                ),
                (
                    "tessellation_cpu_ms",
                    crate::perf_value!(event.tessellation_ms),
                ),
                ("outer_mask_cpu_ms", crate::perf_value!(event.outer_mask_ms)),
                ("frame", crate::perf_value!(pending.receipt.frame)),
                ("pass", crate::perf_value!(pending.receipt.pass)),
                ("clock_origin", crate::perf_value!("first_accepted_curl")),
            ]);
            if let MotionClock::Running { start_at } = ledger.motion {
                fields.extend([
                    (
                        "accept_to_first_curl_ms",
                        crate::perf_value!(
                            (start_at
                                .saturating_duration_since(event.accepted_at)
                                .as_secs_f64()
                                * 1000.0)
                        ),
                    ),
                    (
                        "motion_elapsed_ms",
                        crate::perf_value!(
                            (event
                                .projected_at
                                .saturating_duration_since(start_at)
                                .as_secs_f64()
                                * 1000.0)
                        ),
                    ),
                    (
                        "output_motion_elapsed_ms",
                        crate::perf_value!(
                            (now.saturating_duration_since(start_at).as_secs_f64() * 1000.0)
                        ),
                    ),
                ]);
            }
            if let Some(proof) = event.proof {
                fields.push(("unit", proof));
            }
            // Projection statistics alone do not prove which shapes survived
            // the rest of the UI pass. Keep the ordered final payload beside
            // the same frame/pass receipt, only under the existing perf switch.
            fields.push((
                "output_paint",
                SafeValue::array(output_paint_diagnostics(&output.shapes)),
            ));
            fields.push(("submitted_pages",SafeValue::array(pending.receipt.pages().iter().map(|(occurrence,source,native,area)|crate::perf_fields!("idx": occurrence.idx, "role": occurrence.role, "navigation_anchor_idx": occurrence.navigation_anchor_idx, "source_texture_id": crate::log_words::texture_id(*source), "native_texture_id": crate::log_words::texture_id(*native), "visible_area": area).into_safe_value()))));
        }
        match (event.kind, ledger.status) {
            (SubmissionKind::Curl, SubmissionStatus::Offered) => {
                ledger.status = SubmissionStatus::Started;
                emit(
                    &event.fact,
                    event.tracker.style,
                    "start",
                    "curl_submitted",
                    &fields,
                );
                emit(
                    &event.fact,
                    event.tracker.style,
                    "frame",
                    "curl_submitted",
                    &fields,
                );
            }
            (SubmissionKind::Curl, SubmissionStatus::Started) => {
                emit(
                    &event.fact,
                    event.tracker.style,
                    "frame",
                    "curl_submitted",
                    &fields,
                );
            }
            (SubmissionKind::Canonical, SubmissionStatus::Started) => {
                ledger.status = SubmissionStatus::Finished;
                ledger.canonical_visible = true;
                emit(
                    &event.fact,
                    event.tracker.style,
                    "finish",
                    "canonical_submitted",
                    &fields,
                );
                emit(
                    &event.fact,
                    event.tracker.style,
                    "fully_visible",
                    "canonical_submitted",
                    &fields,
                );
            }
            (SubmissionKind::Canonical, SubmissionStatus::Cancelled)
                if !ledger.canonical_visible
                    && visible_pages == (1 << pending.receipt.pages().len()) - 1 =>
            {
                ledger.canonical_visible = true;
                emit(
                    &event.fact,
                    event.tracker.style,
                    "fully_visible",
                    "canonical_after_cancel",
                    &fields,
                );
            }
            (SubmissionKind::Canonical, SubmissionStatus::Offered) => {
                ledger.status = SubmissionStatus::Cancelled;
                emit(
                    &event.fact,
                    event.tracker.style,
                    "skip",
                    "canonical_without_accepted_curl",
                    &[],
                );
            }
            _ => {}
        }
        if matches!(
            ledger.status,
            SubmissionStatus::Started | SubmissionStatus::Finished
        ) || canonical_after_cancel
        {
            for (i, (occurrence, _, _, area)) in pending.receipt.pages().iter().enumerate() {
                let bit = 1 << i;
                if visible_pages & bit != 0 && ledger.visible_pages & bit == 0 {
                    ledger.visible_pages |= bit;
                    let mut page_fields = fields.clone();
                    page_fields.extend([
                        ("idx", crate::perf_value!(occurrence.idx)),
                        ("role", crate::perf_value!(occurrence.role)),
                        ("visible_area", crate::perf_value!((*area))),
                    ]);
                    emit(
                        &event.fact,
                        event.tracker.style,
                        "first_visible",
                        if pending.receipt.curl {
                            "curl_page_submitted"
                        } else {
                            "canonical_page_submitted"
                        },
                        &page_fields,
                    );
                }
            }
        }
    }
}

fn same_submitted_pages(a: &SubmittedUnitReceipt, b: &SubmittedUnitReceipt) -> bool {
    !b.curl
        && match (&a.binding, &b.binding) {
            (SubmittedContentBinding::Ordinary, SubmittedContentBinding::Ordinary) => true,
            (SubmittedContentBinding::Presentation(a), SubmittedContentBinding::Presentation(b)) => a == b,
            _ => false,
        }
        && a.matches_flat_pages(b.destination, b.pages.as_slice().iter().map(|(o, s, p, _)| (*o, *s, *p)))
        // Replaying an output also preserves its exact screen order.
        && a.pages.as_slice().iter().map(|p| p.0).eq(b.pages.as_slice().iter().map(|p| p.0))
}

fn cancel_pending_submission(pending: PendingSubmission, reason: &'static str) {
    if let Some(event) = pending.event {
        let status = event.tracker.end();
        if status == SubmissionStatus::Started {
            emit(&event.fact, event.tracker.style, "cancel", reason, &[]);
        } else if status == SubmissionStatus::Offered {
            emit(&event.fact, event.tracker.style, "skip", reason, &[]);
        }
    }
}

#[derive(Clone)]
struct PaintedUnit {
    binding: PageTurnUnitBinding,
    pages: Vec<PreparedPagedPage>,
    white: Option<(egui::Rect, egui::Rect)>,
    reserved_bytes: Arc<AtomicU64>,
    evidence: AcceptanceEvidence,
}

// These read-only projections all come from the single immutable binding owner.
impl std::ops::Deref for PaintedUnit {
    type Target = PageTurnUnitBinding;
    fn deref(&self) -> &Self::Target {
        &self.binding
    }
}

/// Quality publication changes source_gen, not the document edits or viewing policy.
#[derive(Clone, PartialEq)]
struct PageTurnContent {
    crop: Option<crate::export_crop::CropSettings>,
    edit: crate::app::EditResultKey,
    params: crate::adjustment::AdjustParams,
    comic_generation: u64,
    gap: u32,
    rotation: crate::rotation_db::Rotation,
    free_rotation_rad: f32,
}

#[derive(Clone)]
struct AcceptedSource {
    occurrence: SpreadPageOccurrence,
    resource: crate::gpu_lanczos::FullscreenPaintPayload,
    source_mipmapped: bool,
    quality: &'static str,
}

struct AcceptedSources(Vec<AcceptedSource>, PageTurnUnitBinding);

impl AcceptedSources {
    fn diagnostics(&self) -> SafeValue {
        if !crate::perf::is_enabled() {
            return crate::perf_value!(None::<u64>);
        }
        SafeValue::array(self.0.iter().map(|source| {
            let mut allocation = material_diagnostics(&source.resource);
            if let crate::gpu_lanczos::FullscreenPaintPayload::NormalResource(resource) = &source.resource {
                let input_bytes = crate::vram_budget::texture_size_texels(resource.size(), source.source_mipmapped) as u64 * 4;
                let output_bytes = resource.lanczos_output().map_or(0, |output| output.size()[0] as u64 * output.size()[1] as u64 * 4);
                allocation.insert("retained_bytes", crate::perf_value!(input_bytes + output_bytes));
            }
            crate::perf_fields!(
                "idx": source.occurrence.idx,
                "quality": source.quality,
                "temporary_input": matches!(source.resource, crate::gpu_lanczos::FullscreenPaintPayload::NormalResource(_)),
                "input_mipmapped": source.source_mipmapped,
                "allocation": allocation.into_safe_value()
            ).into_safe_value()}))
    }

    fn account(&self, accountant: &mut crate::vram_budget::VramAccountant) {
        for source in &self.0 {
            // Before ordinary prepare this is an input lease. It remains real
            // resident memory, then is replaced by the prepared material once.
            if let crate::gpu_lanczos::FullscreenPaintPayload::NormalResource(resource) =
                &source.resource
            {
                accountant.add_texture(
                    crate::vram_budget::VramSubsystem::PageTurnPresentation,
                    resource.source_texture(),
                    source.source_mipmapped,
                );
                if let Some(output) = resource.lanczos_output() {
                    accountant.add_texture_id(
                        crate::vram_budget::VramSubsystem::PageTurnPresentation,
                        output.texture_id(),
                        output.size(),
                        false,
                    );
                }
            } else {
                source.resource.account_material(accountant);
            }
        }
    }
}

impl PaintedUnit {
    fn material_diagnostics(&self) -> SafeValue {
        if !crate::perf::is_enabled() {
            return crate::perf_value!(None::<u64>);
        }
        SafeValue::array(self.pages
                .iter()
                .map(|page| crate::perf_fields!("idx": page.occurrence.idx, "allocation": material_diagnostics(&page.resource).into_safe_value()).into_safe_value())
                )
    }
    fn select_flat(previous: Arc<Self>, current: &Arc<Self>) -> Arc<Self> {
        if previous.evidence.was_accepted()
            && previous.content == current.content
            && previous.same_material_and_geometry(current)
        {
            previous
        } else {
            current.clone()
        }
    }
    fn same_material_and_geometry(&self, other: &Self) -> bool {
        self.binding.same_prepared_output(&other.binding)
    }

    fn retained_bytes(&self) -> u64 {
        let mut accountant = crate::vram_budget::VramAccountant::default();
        self.account(&mut accountant);
        accountant.finish().total_bytes()
    }
    fn account(&self, accountant: &mut crate::vram_budget::VramAccountant) {
        for page in &self.pages {
            page.resource.account_material(accountant);
            if let FsBgStyle::Checker(texture) = &page.underlay {
                accountant.add_texture(
                    crate::vram_budget::VramSubsystem::PageTurnPresentation,
                    texture,
                    false,
                );
            }
        }
    }
}

fn material_diagnostics(resource: &crate::gpu_lanczos::FullscreenPaintPayload) -> SafeFields {
    let mut accountant = crate::vram_budget::VramAccountant::default();
    resource.account_material(&mut accountant);
    crate::perf_fields!(
        "kind": if resource.lanczos_output().is_some() { "native" } else { "managed" },
        "source_texture_id": crate::log_words::texture_id(resource.source_texture_id()),
        "paint_texture_id": crate::log_words::texture_id(resource.paint_texture_id()),
        "logical_size": SafeValue::array((resource.size()).into_iter().map(|value| crate::perf_value!(value))),
        "paint_size": SafeValue::array((resource.lanczos_output().map_or(resource.size(), |output| output.size())).into_iter().map(|value| crate::perf_value!(value))),
        "source_handle_retained": resource.source_texture().is_some(),
        "retained_bytes": accountant.finish().total_bytes(),
        "source_uv_domain": resource.visible_source_uv_rect().map(rect_diagnostics)
    )
}

fn same_fit_policy(a: FullscreenFitInput, b: FullscreenFitInput) -> bool {
    match (a, b) {
        (
            FullscreenFitInput::SpecifiedScale {
                size: a,
                max_tenths: am,
                ..
            },
            FullscreenFitInput::SpecifiedScale {
                size: b,
                max_tenths: bm,
                ..
            },
        ) => a == b && am == bm,
        _ => a.mode() == b.mode(),
    }
}

// Reservations are globally deduplicated and include both normal sources and
// prepared ROI outputs. The old 128 MiB ceiling rejected resident 8K comics even
// with ample configured VRAM (2026-10-11: 737 MiB measured, 756 MiB with
// the incoming ROI estimate from previous ordinary prepares).
fn page_turn_pin_limit(budget: crate::vram_budget::VramPoolBudget) -> u64 {
    budget
        .fullscreen_bytes
        .map_or(1024 * 1024 * 1024, |bytes| bytes / 10)
}

fn page_turn_budget(app: &App, ctx: &egui::Context) -> crate::vram_budget::VramPoolBudget {
    #[cfg(test)]
    if let Some(budget) = ctx.data(|data| {
        data.get_temp::<crate::vram_budget::VramPoolBudget>(egui::Id::unique(
            "page_turn_test_budget",
        ))
    }) {
        return budget;
    }
    let _ = ctx;
    app.vram_pool_budget()
}

fn same_underlay(a: &FsBgStyle, b: &FsBgStyle) -> bool {
    match (a, b) {
        (FsBgStyle::Solid(a), FsBgStyle::Solid(b)) => a == b,
        (FsBgStyle::Checker(a), FsBgStyle::Checker(b)) => a.id() == b.id(),
        _ => false,
    }
}

/// Weak inventory includes mounted, parked and in-flight batches without owning texels.
#[derive(Default)]
pub(crate) struct PageTurnLeaseInventory {
    units: Vec<Weak<PaintedUnit>>,
    sources: Vec<Weak<AcceptedSources>>,
}

impl PageTurnLeaseInventory {
    fn register(&mut self, unit: &Arc<PaintedUnit>) {
        self.units.retain(|u| u.strong_count() != 0);
        let weak = Arc::downgrade(unit);
        if !self.units.iter().any(|u| Weak::ptr_eq(u, &weak)) {
            self.units.push(weak);
        }
    }
    pub(crate) fn account(&self, accountant: &mut crate::vram_budget::VramAccountant) {
        for unit in self.units.iter().filter_map(Weak::upgrade) {
            unit.account(accountant);
        }
        for sources in self.sources.iter().filter_map(Weak::upgrade) {
            sources.account(accountant);
        }
    }
    #[cfg(test)]
    fn reserved_bytes(&self) -> u64 {
        let mut accountant = crate::vram_budget::VramAccountant::default();
        self.account_reserved(&mut accountant);
        accountant.finish().total_bytes()
    }
    fn account_reserved(&self, accountant: &mut crate::vram_budget::VramAccountant) {
        for unit in self.units.iter().filter_map(Weak::upgrade) {
            if unit.reserved_bytes.load(Ordering::Relaxed) != 0 {
                unit.account(accountant);
            }
        }
        for sources in self.sources.iter().filter_map(Weak::upgrade) {
            sources.account(accountant);
        }
    }
    fn reservation_bytes_with(&self, unit: &PaintedUnit) -> u64 {
        let mut accountant = crate::vram_budget::VramAccountant::default();
        self.account_reserved(&mut accountant);
        unit.account(&mut accountant);
        accountant.finish().total_bytes()
    }
}

struct AcceptedOffer {
    fact: ViewerOperationFact,
    ready_sources: Arc<AcceptedSources>,
    resident_bytes: u64,
    pin_bytes: u64,
    accepted_at: Instant,
    duration: Duration,
    forward: bool,
    style: PageTurnAnimationStyle,
    submission: Arc<SubmissionTracker>,
}

struct PreparedLeaf {
    outgoing: crate::page_turn_animation::CanonicalUnit,
    incoming: crate::page_turn_animation::CanonicalUnit,
    direction: crate::page_turn_animation::TurnDirection,
    recipe: MotionRecipe,
    prepare_cpu_ms: f64,
}

#[derive(Clone, Copy, Debug)]
enum MotionRecipe {
    Curl(crate::page_turn_animation::TurnRecipe),
    Slide(crate::page_turn_animation::SlideRecipe),
}

impl PreparedLeaf {
    fn project(
        &self,
        progress: f32,
        measure: bool,
    ) -> Result<
        crate::page_turn_animation::TurnProjection,
        crate::page_turn_animation::ProjectionFailure,
    > {
        match self.recipe {
            MotionRecipe::Curl(recipe) => crate::page_turn_animation::project_prepared(
                &self.outgoing,
                &self.incoming,
                self.direction,
                recipe,
                progress,
                measure,
            ),
            MotionRecipe::Slide(recipe) => crate::page_turn_animation::project_slide(
                &self.outgoing,
                &self.incoming,
                self.direction,
                recipe,
                progress,
                measure,
            ),
        }
    }
}

/// The UI owns the motion clock; the output hook only publishes its first
/// accepted timestamp through the operation's existing submission ledger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MotionClock {
    AwaitingAcceptedOutput,
    Running { start_at: Instant },
}

impl MotionClock {
    fn progress(&self, now: Instant, duration: Duration) -> f32 {
        match *self {
            Self::AwaitingAcceptedOutput => 0.0,
            Self::Running { start_at } => {
                now.saturating_duration_since(start_at).as_secs_f32() / duration.as_secs_f32()
            }
        }
    }
}

fn presentation_now() -> Instant {
    #[cfg(test)]
    if let Some(now) = clock_tests::now() {
        return now;
    }
    Instant::now()
}

fn prepare_leaf(
    outgoing: &PaintedUnit,
    incoming: &PaintedUnit,
    forward: bool,
    style: PageTurnAnimationStyle,
) -> Result<PreparedLeaf, &'static str> {
    let start = crate::perf::is_enabled().then(Instant::now);
    let outgoing = canonical_unit(outgoing)?;
    let input = canonical_unit(incoming)?;
    let direction = crate::page_turn_animation::TurnDirection {
        reading_rtl: incoming.reading_rtl,
        forward,
    };
    let recipe = match style {
        PageTurnAnimationStyle::Curl => {
            crate::page_turn_animation::prepare_turn(&outgoing, &input, direction)
                .map(MotionRecipe::Curl)
        }
        PageTurnAnimationStyle::Slide => {
            crate::page_turn_animation::prepare_slide(&outgoing, &input, direction)
                .map(MotionRecipe::Slide)
        }
    }
    .map_err(|e| e.sub_check())?;
    Ok(PreparedLeaf {
        outgoing,
        incoming: input,
        direction,
        recipe,
        prepare_cpu_ms: start.map_or(0.0, |s| s.elapsed().as_secs_f64() * 1000.0),
    })
}

enum PresentationState {
    Inactive,
    Flat(Arc<PaintedUnit>),
    Offered {
        outgoing: Arc<PaintedUnit>,
        offer: AcceptedOffer,
    },
    Turning {
        outgoing: Arc<PaintedUnit>,
        incoming: Arc<PaintedUnit>,
        offer: AcceptedOffer,
        projection: PreparedLeaf,
        clock: MotionClock,
    },
    Completing {
        incoming: Arc<PaintedUnit>,
        completion: FlatCompletion,
        continuation: Option<ResolvedPageTurnNavigation>,
        diagnostics: CompletionDiagnostics,
    },
}

/// Correlates the mandatory flat with the original turn without keeping its
/// outgoing resources or an effect clock alive.
struct CompletionDiagnostics {
    fact: ViewerOperationFact,
    style: PageTurnAnimationStyle,
    tracker: Arc<SubmissionTracker>,
    accepted_at: Instant,
}

impl CompletionDiagnostics {
    fn from_offer(offer: &AcceptedOffer) -> Self {
        Self {
            fact: offer.fact,
            style: offer.style,
            tracker: offer.submission.clone(),
            accepted_at: offer.accepted_at,
        }
    }
}

/// Input observation is a transaction projection, never a navigation request or queue.
#[derive(Default)]
struct OperationTransaction {
    facts: Vec<ViewerOperationFact>,
    disposition: OperationDisposition,
    observed_frame: Option<(egui::ViewportId, u64)>,
}

#[derive(Default, PartialEq, Eq)]
enum OperationDisposition {
    #[default]
    Available,
    Claimed,
    Cancelled,
    Excluded,
}

fn same_operation(a: &ViewerOperationFact, b: &ViewerOperationFact) -> bool {
    a.destination == b.destination
        && a.operation_id == b.operation_id
        && a.source == b.source
        && a.phase == b.phase
}

pub(crate) struct PageTurnPresentation {
    state: PresentationState,
    transaction: OperationTransaction,
}

impl Default for PageTurnPresentation {
    fn default() -> Self {
        Self {
            state: PresentationState::Inactive,
            transaction: OperationTransaction::default(),
        }
    }
}

impl PageTurnPresentation {
    pub(crate) fn has_pending_page_move(&self) -> bool {
        matches!(
            self.state,
            PresentationState::Offered { .. }
                | PresentationState::Turning { .. }
                | PresentationState::Completing { .. }
        )
    }

    /// Page destinations retired with the current animation or its accepted continuation.
    pub(crate) fn owns_cancelled_page_target(&self, idx: usize) -> bool {
        match &self.state {
            PresentationState::Offered { offer, .. } => offer.ready_sources.1.layout.anchor == idx,
            PresentationState::Turning { incoming, .. } => incoming.binding.layout.anchor == idx,
            PresentationState::Completing {
                incoming,
                continuation,
                ..
            } => {
                incoming.binding.layout.anchor == idx
                    || continuation
                        .as_ref()
                        .is_some_and(|command| command.target_idx == idx)
            }
            PresentationState::Inactive | PresentationState::Flat(_) => false,
        }
    }

    pub(crate) fn has_flat_completion(&self) -> bool {
        matches!(self.state, PresentationState::Completing { .. })
    }
    pub(crate) fn cancel_for_settings(&mut self, leases: &mut PageTurnLeaseInventory) {
        self.cancel("settings_changed");
        match &mut self.state {
            PresentationState::Flat(_) => self.state = PresentationState::Inactive,
            PresentationState::Completing {
                incoming,
                completion,
                ..
            } => {
                // The old output's hook can still accept its receipt later.
                // Give the next canonical geometry its own acceptance evidence.
                *incoming = Arc::new(PaintedUnit {
                    evidence: AcceptanceEvidence::Deferred(Arc::new(AtomicBool::new(false))),
                    ..(**incoming).clone()
                });
                leases.register(incoming);
                *completion = FlatCompletion::NeedFlat;
            }
            _ => {}
        }
        // A continuation has its own immutable fact. Old raw input is not
        // eligible for a new offer when the setting is turned on again.
        self.transaction = OperationTransaction::default();
    }
    pub(crate) fn cancel(&mut self, reason: &'static str) {
        self.cancel_with_fields(reason, &[]);
    }
    pub(super) fn cancel_with_fields(&mut self, reason: &'static str, extra: &[(&str, SafeValue)]) {
        let old = std::mem::replace(&mut self.state, PresentationState::Inactive);
        match old {
            PresentationState::Turning {
                incoming, offer, ..
            } => {
                let previous = offer.submission.end();
                if matches!(
                    previous,
                    SubmissionStatus::Offered | SubmissionStatus::Started
                ) {
                    let mut fields = extra.to_vec();
                    fields.push((
                        "retain_bytes",
                        crate::perf_value!(incoming.retained_bytes()),
                    ));
                    emit(
                        &offer.fact,
                        offer.style,
                        if previous == SubmissionStatus::Started {
                            "cancel"
                        } else {
                            "skip"
                        },
                        reason,
                        &fields,
                    );
                }
                self.state = PresentationState::Completing {
                    incoming,
                    completion: FlatCompletion::NeedFlat,
                    continuation: None,
                    diagnostics: CompletionDiagnostics::from_offer(&offer),
                };
                self.transaction.disposition = OperationDisposition::Cancelled;
            }
            PresentationState::Offered { outgoing, offer } => {
                emit(&offer.fact, offer.style, "skip", reason, extra);
                offer.submission.end();
                // No projected batch existed; ordinary flat leases remain accounted.
                outgoing.reserved_bytes.store(0, Ordering::Relaxed);
                self.state = PresentationState::Flat(outgoing);
                self.transaction.disposition = OperationDisposition::Cancelled;
            }
            other => self.state = other,
        }
    }
    pub(crate) fn deactivate(&mut self, reason: &'static str) {
        self.cancel(reason);
        self.state = PresentationState::Inactive;
        self.transaction = OperationTransaction::default();
    }
    pub(crate) fn observe(&mut self, facts: Vec<ViewerOperationFact>) {
        // Empty/poll observations cannot erase a claimed transaction and make
        // the same immutable batch eligible again during a replay pass.
        if facts.is_empty() {
            return;
        }
        if self.transaction.facts.len() == facts.len()
            && self
                .transaction
                .facts
                .iter()
                .all(|a| facts.iter().any(|b| same_operation(a, b)))
        {
            return;
        }
        let observed_frame = self.transaction.observed_frame;
        self.transaction = OperationTransaction {
            facts,
            disposition: OperationDisposition::Available,
            observed_frame,
        };
        let started = match &self.state {
            PresentationState::Offered { offer, .. } | PresentationState::Turning { offer, .. } => {
                Some(offer.fact)
            }
            _ => None,
        };
        if let Some(started) = started
            && self.transaction.facts.iter().any(|f| {
                f.destination == started.destination
                    && (f.operation_id != started.operation_id
                        || f.phase == OperationPhase::Continuous)
            })
        {
            self.cancel("new_operation");
        }
    }
    fn observe_for_frame(
        &mut self,
        frame: (egui::ViewportId, u64),
        mut facts: Vec<ViewerOperationFact>,
    ) {
        if facts.is_empty() {
            if self.transaction.observed_frame != Some(frame)
                && self.transaction.disposition == OperationDisposition::Available
            {
                self.transaction.facts.clear();
                self.transaction.observed_frame = Some(frame);
            }
            return;
        }
        if self.transaction.observed_frame == Some(frame) {
            for previous in &self.transaction.facts {
                if !facts.iter().any(|f| same_operation(f, previous)) {
                    facts.push(*previous);
                }
            }
        }
        self.observe(facts);
        self.transaction.observed_frame = Some(frame);
    }
    fn take_candidate(&mut self) -> Option<ViewerOperationFact> {
        let fact = (self.transaction.disposition == OperationDisposition::Available
            && self.transaction.facts.len() == 1)
            .then(|| self.transaction.facts[0])
            .filter(|f| f.phase == OperationPhase::Press)?;
        self.transaction.disposition = OperationDisposition::Claimed;
        Some(fact)
    }

    #[cfg(test)]
    pub(crate) fn continuation_flat_accepted_for_test(&self) -> Option<bool> {
        match &self.state {
            PresentationState::Completing { completion, .. } => Some(match completion {
                FlatCompletion::NeedFlat => false,
                FlatCompletion::Submitted(receipt) => receipt.was_accepted(),
            }),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn continuation_operation_for_test(&self) -> Option<(ViewerOperationId, usize)> {
        match &self.state {
            PresentationState::Completing {
                continuation: Some(command),
                ..
            } => Some((command.fact.operation_id, command.target_idx)),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn seed_operation_for_test(
        &mut self,
        destination: PresentationDestination,
        batch: u64,
    ) {
        self.observe(vec![ViewerOperationFact {
            destination,
            operation_id: ViewerOperationId::Pad { batch, ordinal: 0 },
            source: destination.viewport,
            phase: OperationPhase::Press,
            cause: "test",
            diagnostic_input_seq: 0,
        }]);
    }

    #[cfg(test)]
    pub(crate) fn operation_for_test(&self) -> Option<(PresentationDestination, u64)> {
        self.transaction.facts.first().and_then(|f| {
            if let ViewerOperationId::Pad { batch, .. } = f.operation_id {
                Some((f.destination, batch))
            } else {
                None
            }
        })
    }
}

fn emit(
    fact: &ViewerOperationFact,
    style: PageTurnAnimationStyle,
    kind: &'static str,
    reason: &'static str,
    extra: &[(&str, SafeValue)],
) {
    #[cfg(test)]
    TEST_EVENTS.with(|events| events.borrow_mut().push((*fact, kind, reason)));
    #[cfg(test)]
    TEST_STYLED_EVENTS.with(|events| events.borrow_mut().push((kind, reason, style)));
    #[cfg(test)]
    if reason == "source_geometry_or_binding_changed" {
        TEST_CANCEL_DIAGNOSTICS.with(|events| {
            events
                .borrow_mut()
                .push(SafeFields::from_pairs(extra.iter().cloned()).into_value());
        });
    }
    // One line per lifecycle transition, never per projected frame. A normal
    // log must distinguish an unoffered turn from a submitted curl cancelled
    // before the observer saw it; perf logging is optional in real reports.
    if matches!(kind, "skip" | "start" | "cancel" | "finish") {
        let sub_check = extra
            .iter()
            .find(|(key, _)| *key == "sub_check")
            .and_then(|(_, value)| value.string_text())
            .unwrap_or_else(|| crate::safe_format!("{reason}"));
        crate::log!(
            "[page-turn] {kind} reason={reason} sub_check={sub_check} operation={:?} context={:?}",
            fact.operation_id.log_text(),
            fact.destination.context.serial()
        );
        if reason == "source_geometry_or_binding_changed" {
            crate::log!(
                "[page-turn] binding_mismatch {}",
                SafeFields::from_pairs(extra.iter().cloned()).json_text()
            );
        }
    }
    if !crate::perf::is_enabled() {
        return;
    }
    let mut fields = crate::perf_fields!(
        "style": style_name(style),
        "context": fact.destination.context.serial(),
        "window": match fact.destination.window {
            Some(id) => crate::perf_value!(id),
            None => crate::perf_value!("main"),
        },
        "viewport": crate::log_words::viewport_id(fact.destination.viewport),
        "source_viewport": crate::log_words::viewport_id(fact.source),
        "operation_id": fact.operation_id.log_text(),
        "phase": match fact.phase {
            OperationPhase::Press => "Press",
            OperationPhase::Repeat => "Repeat",
            OperationPhase::Continuous => "Continuous",
        },
        "cause": fact.cause,
        "reason": reason,
    );
    for (name, value) in extra {
        fields.insert(name, value.clone());
    }
    crate::perf_event!(
        "page_turn_animation",
        kind,
        seq = fact.diagnostic_input_seq,
        fields
    );
}

fn style_name(style: PageTurnAnimationStyle) -> &'static str {
    match style {
        PageTurnAnimationStyle::Curl => "curl",
        PageTurnAnimationStyle::Slide => "slide",
    }
}

#[cfg(test)]
thread_local! {
    static TEST_STYLED_EVENTS: std::cell::RefCell<Vec<(&'static str, &'static str, PageTurnAnimationStyle)>> = const { std::cell::RefCell::new(Vec::new()) };
    static TEST_EVENTS: std::cell::RefCell<Vec<(ViewerOperationFact, &'static str, &'static str)>> = const { std::cell::RefCell::new(Vec::new()) };
    static TEST_CANCEL_DIAGNOSTICS: std::cell::RefCell<Vec<serde_json::Value>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
pub(crate) fn take_test_events() -> Vec<(ViewerOperationFact, &'static str, &'static str)> {
    TEST_EVENTS.with(|events| std::mem::take(&mut *events.borrow_mut()))
}

impl App {
    #[cfg(test)]
    pub(crate) fn page_turn_gpu_fingerprint_for_test(&self) -> String {
        let unit = |unit: &Arc<PaintedUnit>| {
            format!(
                "{:p}:{}:{}",
                Arc::as_ptr(unit),
                unit.reserved_bytes.load(Ordering::Relaxed),
                unit.material_diagnostics().as_value()
            )
        };
        let state = match &self.page_turn_presentation.state {
            PresentationState::Inactive => "inactive".to_owned(),
            PresentationState::Flat(u) => format!("flat:{}", unit(u)),
            PresentationState::Offered { outgoing, offer } => format!(
                "offered:{}:{:p}:{:p}",
                unit(outgoing),
                Arc::as_ptr(&offer.ready_sources),
                Arc::as_ptr(&offer.submission)
            ),
            PresentationState::Turning {
                outgoing,
                incoming,
                offer,
                ..
            } => format!(
                "turning:{}:{}:{:p}:{:p}",
                unit(outgoing),
                unit(incoming),
                Arc::as_ptr(&offer.ready_sources),
                Arc::as_ptr(&offer.submission)
            ),
            PresentationState::Completing {
                incoming,
                completion,
                diagnostics,
                ..
            } => {
                let receipt = match completion {
                    FlatCompletion::NeedFlat => "need".to_owned(),
                    FlatCompletion::Submitted(r) => format!(
                        "{}:{}:{}:{:?}",
                        r.frame,
                        r.pass,
                        r.was_accepted(),
                        r.pages()
                    ),
                };
                format!(
                    "completing:{}:{}:{:p}",
                    unit(incoming),
                    receipt,
                    Arc::as_ptr(&diagnostics.tracker)
                )
            }
        };
        format!(
            "{}:leases={}",
            state,
            self.page_turn_leases.reserved_bytes()
        )
    }

    /// Existing accepted output, never CPU readiness or a newly registered
    /// texture, authorizes background work for the following unit.
    pub(crate) fn page_turn_current_unit_presented(&self) -> bool {
        self.page_turn_presented_current_unit().is_some()
    }

    /// The badge shares this pass's output with the drawn turn/landing, so it
    /// uses submission identity once motion is Running, or for a flat landing.
    /// AwaitingAcceptedOutput still holds the old spread at p=0. The navigation
    /// observer separately requires an accepted canonical flat.
    pub(super) fn fs_navigation_target_presented_by_page_turn(
        &self,
        ctx: &egui::Context,
        sources: &FsNavigatorTextureSources,
    ) -> bool {
        let FsDisplayUnitSubmission::Paged(receipt) = &sources.submission else {
            return false;
        };
        let unit = match &self.page_turn_presentation.state {
            PresentationState::Turning {
                incoming,
                clock: MotionClock::Running { .. },
                ..
            }
            | PresentationState::Completing { incoming, .. } => incoming,
            // Ordinary flat output belongs to the navigation observer. It
            // must not conceal a new wait merely because Flat(target) survived.
            _ => return false,
        };
        let SubmittedContentBinding::Presentation(content) = &receipt.binding else {
            return false;
        };
        let Some(FsNavigationSequenceTarget::Display(target)) = self
            .fs_holdover_tex
            .as_deref()
            .and_then(FsHoldover::navigation_sequence)
            .map(|sequence| &sequence.target)
        else {
            return false;
        };
        receipt.frame == ctx.cumulative_frame_nr()
            && receipt.pass == ctx.cumulative_pass_nr()
            && receipt.destination == unit.destination
            && self.page_turn_unit_matches_current(unit)
            && *content == unit.binding
            && receipt.content_matches(self)
            && unit.pages.len() == receipt.pages().len()
            && unit.pages.len() == sources.pages.len()
            // A running curl may occlude an incoming page. Match the submitted materials,
            // not canonical visibility/acceptance evidence.
            && unit.pages.iter().zip(receipt.pages()).zip(&sources.pages).all(
                |((page, (occurrence, source, paint, _)), selected)| {
                    page.occurrence == *occurrence
                        && selected.occurrence == *occurrence
                        && page.resource.source_texture_id() == *source
                        && selected.resource.source_texture_id() == *source
                        && page.resource.paint_texture_id() == *paint
                        && selected.resource.paint_texture_id() == *paint
                },
            )
            && target.items_generation == self.items_generation
            && self.fullscreen_idx == Some(target.anchor_idx)
            && target.pages().iter().all(|idx| {
                unit.pages.iter().any(|page| {
                    page.occurrence == SpreadPageOccurrence::navigation(*idx, target.anchor_idx)
                })
            })
    }

    fn page_turn_presented_unit(&self) -> Option<&PaintedUnit> {
        Some(match &self.page_turn_presentation.state {
            PresentationState::Flat(unit) if unit.evidence.was_accepted() => unit,
            PresentationState::Turning {
                incoming,
                clock: MotionClock::Running { .. },
                ..
            } => incoming,
            PresentationState::Completing { incoming, .. } if incoming.evidence.was_accepted() => {
                incoming
            }
            _ => return None,
        })
    }

    /// Evidence admission precedes topology resolution. It does not authorize
    /// work until the same unit's current semantic binding is checked as well.
    pub(super) fn page_turn_has_output_evidence(&self) -> bool {
        self.page_turn_presented_unit().is_some()
    }

    fn page_turn_presented_current_unit(&self) -> Option<&PaintedUnit> {
        let unit = self.page_turn_presented_unit()?;
        self.page_turn_unit_matches_current(unit).then_some(unit)
    }

    fn page_turn_unit_matches_current(&self, unit: &PaintedUnit) -> bool {
        // This is proof that this unit has been presented. Current view inputs
        // belong to prepare/Turning comparisons and each actual output receipt.
        self.fullscreen_idx == Some(unit.binding.layout.anchor)
            && unit.binding.matches_prepared_occurrences(&unit.pages)
            && unit.binding.matches_current(self)
    }

    /// Accepted output evidence is independent of current cache quality. Match
    /// the exact held occurrence/source/paint and binding before final publication.
    pub(super) fn page_turn_receipt_matches_held(&self, receipt: &SubmittedUnitReceipt) -> bool {
        let unit = match &self.page_turn_presentation.state {
            PresentationState::Turning { incoming: unit, .. }
            | PresentationState::Completing { incoming: unit, .. } => unit,
            _ => return false,
        };
        receipt.was_accepted()
            && receipt.has_presentation_binding()
            && receipt.content_matches(self)
            && receipt.destination() == self.page_turn_destination()
            && unit.destination == receipt.destination()
            && unit.binding.matches_current(self)
            && receipt.matches_flat_unit(unit)
    }

    /// Preferences and HUD adopt the same global setting before any next turn.
    pub(crate) fn adopt_page_turn_animation_settings(
        &mut self,
        enabled: bool,
        duration_ms: u32,
        style: PageTurnAnimationStyle,
    ) {
        if self.settings.page_turn_animation_enabled != enabled
            || (enabled
                && (self.settings.page_turn_animation_duration_ms != duration_ms
                    || self.settings.page_turn_animation_style != style))
        {
            self.cancel_all_page_turn_effects_for_settings();
        }
        crate::key_input::set_page_turn_ingress_instrumentation_enabled(enabled);
        self.settings.page_turn_animation_enabled = enabled;
        self.settings.page_turn_animation_duration_ms = duration_ms;
        self.settings.page_turn_animation_style = style;
    }

    pub(crate) fn page_turn_pre_draw(&mut self, ctx: &egui::Context) {
        self.service_final_prepare_before_lookup(ctx);
        self.flush_submitted_page_turn_ready(ctx);
        if !self.settings.page_turn_animation_enabled && !self.page_turn_completion_active() {
            let enabled_id = egui::Id::unique("page_turn_input_enabled");
            if ctx.data(|d| d.get_temp::<bool>(enabled_id)) == Some(true) {
                ctx.data_mut(|d| d.insert_temp(enabled_id, false));
            }
            self.page_turn_presentation.deactivate("disabled");
            return;
        }
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("page_turn_input_enabled"), true));
        // The ordinary key handler resolves this same pass owner. Resolve it
        // before observing its immutable edges too: an absent cached owner is
        // deliberately fail-closed, not evidence that this pass blocks keys.
        let keyboard_owner = self.keyboard_owner_for_pass(ctx);
        observe_pointer_transaction(ctx);
        if ctx.viewport_id() == self.page_turn_destination().viewport
            && ctx.input(|i| i.viewport().minimized.unwrap_or(false))
        {
            self.page_turn_presentation.cancel("hidden");
            return;
        }
        if self.fs_loupe_locked || self.page_turn_loupe_hold(ctx) {
            self.page_turn_presentation.cancel("loupe");
            self.page_turn_presentation.transaction.disposition = OperationDisposition::Cancelled;
            return;
        }
        let destination = self.page_turn_destination();
        let source = ctx.viewport_id();
        let mut facts = crate::key_input::operation_key_edges(ctx, source)
            .into_iter()
            .filter(|e| e.pressed())
            .map(|e| ViewerOperationFact {
                destination,
                operation_id: ViewerOperationId::Key(e.operation_id()),
                source,
                phase: if e.repeat() {
                    OperationPhase::Repeat
                } else {
                    OperationPhase::Press
                },
                cause: "key",
                diagnostic_input_seq: self.input_seq,
            })
            .collect::<Vec<_>>();
        let key_admission_blocked =
            !facts.is_empty() && keyboard_owner.blocks_legacy_keymap_shortcuts();
        if key_admission_blocked {
            facts.clear();
        }
        let id = egui::Id::unique(("page_turn_pointer_transaction", source));
        if let Some(mut transaction) = ctx.data(|d| d.get_temp::<PointerTransaction>(id)) {
            let press_id = egui::Id::unique(("page_turn_pointer_presses", source));
            let mut presses = ctx
                .data(|d| d.get_temp::<PointerPresses>(press_id))
                .unwrap_or_default();
            for (delivery, phase, cause) in &mut transaction.facts {
                if *cause == "focus_lost" {
                    // Lifecycle belongs to the receiving window, not a forwarded
                    // key destination. Mark the real delivery once so a replay
                    // cannot cancel a new wheel accepted while still unfocused.
                    if source == destination.viewport {
                        let fresh = matches!(delivery, PointerDelivery::Unrouted(_));
                        if let Some(routed) = delivery.route(destination) {
                            *delivery = routed;
                            if fresh {
                                self.page_turn_presentation.cancel("focus_lost");
                            }
                        }
                    }
                    continue;
                }
                let Some(routed) = delivery.route(destination) else {
                    continue;
                };
                *delivery = routed;
                let operation_id = routed.id().expect("routed pointer delivery has identity");
                for active in &mut presses.buttons {
                    if active.id() == Some(operation_id) {
                        *active = routed;
                    }
                }
                for (_, active) in &mut presses.touches {
                    if active.id() == Some(operation_id) {
                        *active = routed;
                    }
                }
                facts.push(ViewerOperationFact {
                    destination,
                    operation_id,
                    source,
                    phase: *phase,
                    cause,
                    diagnostic_input_seq: self.input_seq,
                });
            }
            ctx.data_mut(|d| {
                d.insert_temp(id, transaction);
                d.insert_temp(press_id, presses);
            });
        }
        self.page_turn_presentation
            .observe_for_frame((ctx.viewport_id(), ctx.cumulative_frame_nr()), facts);
    }

    pub(crate) fn page_turn_external_operation(
        &mut self,
        ctx: &egui::Context,
        operation_id: ViewerOperationId,
        phase: OperationPhase,
        cause: &'static str,
    ) {
        self.page_turn_external_operations(ctx, &[(operation_id, phase, cause)]);
    }

    pub(crate) fn page_turn_external_operations(
        &mut self,
        ctx: &egui::Context,
        operations: &[(ViewerOperationId, OperationPhase, &'static str)],
    ) {
        if !self.settings.page_turn_animation_enabled && !self.page_turn_barrier_active() {
            return;
        }
        let destination = self.page_turn_destination();
        let mut facts = Vec::with_capacity(operations.len());
        for &(operation_id, phase, cause) in operations {
            if let ViewerOperationId::Pad { batch, .. } = operation_id {
                let id = egui::Id::unique("page_turn_pad_destination");
                let original = ctx.data(|d| d.get_temp::<(u64, PresentationDestination)>(id));
                if original.is_some_and(|(old_batch, d)| old_batch == batch && d != destination) {
                    continue;
                }
                if original.is_none_or(|(old_batch, _)| old_batch != batch) {
                    ctx.data_mut(|d| d.insert_temp(id, (batch, destination)));
                }
            }
            if let ViewerOperationId::Slideshow(batch) = operation_id {
                let id = egui::Id::unique("page_turn_slideshow_ingress");
                if ctx.data(|d| d.get_temp::<u64>(id)) != Some(batch) {
                    crate::key_input::trace_page_turn_operation_ingress(
                        || operation_id.log_text(),
                        ctx.viewport_id(),
                        None,
                        "Press",
                        "slideshow_activation",
                    );
                    ctx.data_mut(|d| d.insert_temp(id, batch));
                }
            }
            facts.push(ViewerOperationFact {
                destination,
                operation_id,
                source: ctx.viewport_id(),
                phase,
                cause,
                diagnostic_input_seq: self.input_seq,
            });
        }
        self.page_turn_presentation
            .observe_for_frame((ctx.viewport_id(), ctx.cumulative_frame_nr()), facts);
    }

    pub(super) fn page_turn_allowed_with_display_mirror(&self) -> bool {
        !self.display_mirror_effective_for_view()
    }

    pub(super) fn page_turn_view_eligible(&self, page_idx: usize) -> bool {
        self.settings.page_turn_animation_enabled
            && self.page_turn_allowed_with_display_mirror()
            && self.reading_flow.is_paged()
            && !self.fs_entry_is_animated(page_idx)
            && !self.fs_exclusive_view_active(page_idx).is_some()
            && !self.is_overlay_edit_mode_active()
            && !self.analysis_mode
            && !self.still_adjustment_blocks_actions()
            && !self.fs_zoom_mode_effective()
            && self.fs_zoom_pan().is_none()
            && self.fs_free_rotation.abs() <= TRANSFORM_EPSILON
            && self.sns_split.is_none()
            && self.capture_region_selection.is_none()
            && matches!(self.compare_view_mode, crate::app::CompareViewMode::Off)
            && !self.fs_loupe_locked
            && self
                .items
                .get(page_idx)
                .is_some_and(GridItem::has_page_data)
    }

    fn page_turn_loupe_hold(&self, ctx: &egui::Context) -> bool {
        crate::keyboard_input::focused_key_state_permit(ctx).is_some_and(|permit| {
            self.keymap
                .modifier_held_action(ctx, permit, KeyAction::FsLoupeHold)
        })
    }

    /// Called only after ordinary navigation accepted this operation.
    #[cfg(test)]
    pub(super) fn page_turn_excluded_navigation(
        &mut self,
        ctx: &egui::Context,
        reason: &'static str,
    ) {
        self.page_turn_excluded_navigation_with_operation(ctx, reason, None);
    }

    pub(super) fn page_turn_excluded_navigation_with_operation(
        &mut self,
        ctx: &egui::Context,
        reason: &'static str,
        operation: Option<ViewerOperationId>,
    ) {
        if !self.settings.page_turn_animation_enabled {
            return;
        }
        let destination = self.page_turn_destination();
        let transaction = &mut self.page_turn_presentation.transaction;
        // A resolved handler is the authority that navigation was accepted.
        // Its diagnostic must survive missing/ambiguous ingress, rather than
        // silently returning because an animation candidate could not be made.
        // The child callback hands its resolved identity to ROOT after returning.
        // Their counters are unrelated: an explicit matching destination/identity
        // is the authority, not the receiver's ambient frame number.
        let matched_handoff = operation.is_some_and(|id| {
            transaction
                .facts
                .iter()
                .any(|f| f.operation_id == id && f.destination == destination)
        });
        let frame = (ctx.viewport_id(), ctx.cumulative_frame_nr());
        if !matched_handoff && transaction.observed_frame != Some(frame) {
            *transaction = OperationTransaction {
                observed_frame: Some(frame),
                ..Default::default()
            };
        }
        if !matches!(
            transaction.disposition,
            OperationDisposition::Available | OperationDisposition::Cancelled
        ) {
            return;
        }
        let observed = transaction
            .facts
            .iter()
            .find(|f| {
                f.destination == destination
                    && operation.map_or(transaction.facts.len() == 1, |id| f.operation_id == id)
            })
            .copied();
        let fact = observed.unwrap_or_else(|| ViewerOperationFact {
            destination,
            operation_id: operation.unwrap_or_else(|| {
                ViewerOperationId::UnattributedNavigation(next_operation_batch())
            }),
            source: ctx.viewport_id(),
            phase: OperationPhase::Press,
            cause: match operation {
                Some(ViewerOperationId::Key(_)) => "key",
                Some(ViewerOperationId::Pointer { .. }) => "pointer",
                Some(ViewerOperationId::Pad { .. }) => "pad",
                Some(ViewerOperationId::Slideshow(_)) => "slideshow",
                None | Some(ViewerOperationId::UnattributedNavigation(_)) => {
                    "unidentified_navigation"
                }
            },
            diagnostic_input_seq: self.input_seq,
        });
        let sub_check = if transaction.facts.len() > 1 {
            "multiple_operation_edges"
        } else if observed.is_none() {
            "missing_operation_fact"
        } else {
            "accepted_navigation"
        };
        if observed.is_none() {
            // Retain the accepted diagnostic identity for replay dedup. The
            // Excluded disposition prevents it from becoming an input offer.
            transaction.facts.push(fact);
        }
        self.page_turn_presentation.transaction.disposition = OperationDisposition::Excluded;
        emit(
            &fact,
            self.settings.page_turn_animation_style,
            "skip",
            reason,
            &[("sub_check", crate::perf_value!(sub_check))],
        );
    }

    fn page_turn_content(&self, idx: usize) -> PageTurnContent {
        let mut edit = self.current_edit_result_key(idx);
        // PDF/RAW/AI quality publication may replace the source raster. Edits,
        // item identity, effective adjustments and comic content stay binding.
        edit.source_gen = 0;
        PageTurnContent {
            crop: self.resident_export_crop_for_idx(idx),
            edit,
            params: self.effective_params(idx).clone(),
            comic_generation: self.comic_generation,
            gap: self.settings.spread_page_gap_px,
            rotation: self
                .rotation_cache
                .get(&idx)
                .copied()
                .or_else(|| self.prepared_composed_rotation(idx))
                .unwrap_or(crate::rotation_db::Rotation::None),
            free_rotation_rad: self.fs_free_rotation,
        }
    }

    /// The accepted crop owns its legacy resolution, including a basis that is
    /// still unknown because the raster was too small. Reuse it through normal
    /// adoption and source-quality publication. Read raw document edits here:
    /// calling page_turn_content would recursively resolve this same value.
    pub(crate) fn page_turn_legacy_crop(
        &self,
        idx: usize,
        legacy: crate::export_crop::CropSettings,
    ) -> Option<crate::export_crop::CropSettings> {
        let binding = match &self.page_turn_presentation.state {
            PresentationState::Offered { offer, .. }
                if offer.fact.destination == self.page_turn_destination() =>
            {
                &offer.ready_sources.1
            }
            PresentationState::Turning { incoming, .. }
            | PresentationState::Completing { incoming, .. } => &incoming.binding,
            _ => return None,
        };
        // This projection reads raw edits only. Resolving crop/content here would recurse.
        if !binding.matches_current(self) {
            return None;
        }
        let pages = binding
            .layout
            .composition
            .pages_in_screen_order(binding.mode);
        let content = pages
            .iter()
            .zip(&binding.content)
            .find(|(page, _)| page.idx == idx)?
            .1;
        let crop = content.crop?;
        (legacy.valid_source_size().is_none()
            && legacy.rect == crop.rect
            && legacy.aspect_mode == crop.aspect_mode)
            .then_some(crop)
    }

    /// Resident-only counterpart of ordinary processed + fallback selection.
    /// Incomplete final output is displayable; this never invokes a producer.
    #[cfg(test)]
    pub(crate) fn page_turn_resident_quality_for_test(&self, idx: usize) -> Option<&'static str> {
        self.page_turn_resident_source(idx)
            .map(|(_, quality)| quality)
    }

    fn page_turn_resident_source(
        &self,
        idx: usize,
    ) -> Option<(FullscreenPaintResource, &'static str)> {
        #[cfg(test)]
        crate::app::final_prepare_tests::observe_lookup(self);
        let edit_key = self.current_edit_result_key(idx);
        let final_entry = self
            .final_composite_cache
            .iter()
            .find(|(key, entry)| {
                key.edit_key == edit_key
                    && **key
                        == self.final_composite_key_for_pixels(
                            edit_key,
                            entry.source_size,
                            self.effective_params(idx),
                        )
            })
            .map(|(_, entry)| entry);
        let selected = if self.raw_development_blocked(idx) {
            self.resolve_original_preview_material(idx)
                .map(|t| (t, "preview"))
        } else if let Some(entry) = final_entry {
            let kind = if entry.complete {
                FullscreenPageMaterialKind::Complete
            } else {
                FullscreenPageMaterialKind::Provisional
            };
            let comic = self.comic_cache.get(&idx).filter(|comic| {
                comic.comic_gen == self.comic_generation
                    && comic.preview_scale == 1
                    && comic.dims == entry.pixels.resolution()
                    && Arc::ptr_eq(&comic.base, &entry.pixels)
            });
            if let Some(comic) = comic {
                Some((
                    self.fs_resource_for_accepted_texture(
                        idx,
                        comic.texture.clone(),
                        crate::source_coverage::SourceCoverage::FullSource,
                        comic.display_basis,
                    )
                    .with_page_material_kind(kind),
                    "comic",
                ))
            } else {
                let annotation_waiting = self
                    .page_path_key(idx)
                    .is_some_and(|key| self.cached_comic_doc_has_objects(&key));
                let kind = if annotation_waiting {
                    FullscreenPageMaterialKind::Provisional
                } else {
                    kind
                };
                Some((
                    self.fs_resource_for_accepted_texture(
                        idx,
                        entry.texture.clone(),
                        crate::source_coverage::SourceCoverage::FullSource,
                        entry.display_basis,
                    )
                    .with_page_material_kind(kind),
                    "final",
                ))
            }
        } else if self.colorize_display_requires_final_effect(idx) {
            // Ordinary waiting display also uses a faithful catalog rendition.
            // Never create the rendition at acceptance.
            self.cached_passthrough_material(idx).map(|t| {
                (
                    t.with_page_material_kind(FullscreenPageMaterialKind::Provisional),
                    "faithful_preview",
                )
            })
        } else if let Some(entry) = self.edit_result_cache.get(&edit_key)
            && let Some(texture) = entry.texture.as_ref()
        {
            Some((
                self.fs_resource_for_accepted_texture(
                    idx,
                    texture.clone(),
                    crate::source_coverage::SourceCoverage::FullSource,
                    entry.display_basis,
                )
                .with_page_material_kind(self.fs_lower_layer_material_kind(idx)),
                "edit",
            ))
        } else if let Some((material, _, quality)) = self.exact_resident_edit_stage(idx) {
            Some((
                material.with_page_material_kind(self.fs_lower_layer_material_kind(idx)),
                quality,
            ))
        } else {
            self.resolve_original_preview_material(idx)
                .map(|t| {
                    let quality = if matches!(
                        self.fs_cache.get(&idx),
                        Some(FsCacheEntry::RawPreview { .. })
                    ) {
                        "preview"
                    } else {
                        "normal"
                    };
                    (
                        t.with_page_material_kind(self.fs_lower_layer_material_kind(idx)),
                        quality,
                    )
                })
                .or_else(|| {
                    self.fs_thumbnail_resource_for_display(idx)
                        .ok()
                        .map(|t| (t, "thumbnail"))
                })
        }?;
        self.display_texture_matches_page(selected.0.source_texture(), idx)
            .then_some(selected)
    }

    #[cfg(test)]
    fn page_turn_normal_ready_texture(&self, idx: usize) -> Option<egui::TextureHandle> {
        self.page_turn_resident_source(idx)
            .map(|(resource, _)| resource.source_texture().clone())
    }

    /// The immutable accepted source owns the turn until its canonical flat is
    /// adopted. Ordinary producers still run; their upgrades become visible next.
    pub(super) fn page_turn_held_resource(
        &self,
        idx: usize,
    ) -> Option<crate::gpu_lanczos::FullscreenPaintPayload> {
        if !self.page_turn_allowed_with_display_mirror() {
            return None;
        }
        if self.settings.page_turn_animation_enabled && !self.page_turn_view_eligible(idx) {
            return None;
        }
        if !self.settings.page_turn_animation_enabled
            && !matches!(
                self.page_turn_presentation.state,
                PresentationState::Completing { .. }
            )
        {
            return None;
        }
        match &self.page_turn_presentation.state {
            PresentationState::Offered { offer, .. }
                if offer.ready_sources.1.matches_current(self) =>
            {
                offer
                    .ready_sources
                    .0
                    .iter()
                    .find(|source| source.occurrence.idx == idx)
                    .map(|source| source.resource.clone())
            }
            PresentationState::Turning { incoming, .. }
            | PresentationState::Completing { incoming, .. }
                if incoming.binding.matches_current(self) =>
            {
                incoming
                    .pages
                    .iter()
                    .find(|page| page.occurrence.idx == idx)
                    .map(|page| page.resource.clone())
            }
            _ => None,
        }
    }

    /// Frozen geometry is value-only; it does not reacquire a source texture
    /// merely to recover fit/aspect metadata after ordinary cache eviction.
    #[cfg(test)]
    pub(super) fn page_turn_held_transform(&self, idx: usize) -> Option<DisplayedImageTransform> {
        self.page_turn_held_resource(idx)?;
        match &self.page_turn_presentation.state {
            PresentationState::Turning { incoming, .. }
            | PresentationState::Completing { incoming, .. } => incoming
                .pages
                .iter()
                .find(|page| page.occurrence.idx == idx)
                .map(|page| page.transform),
            _ => None,
        }
    }

    /// Use the same view boundary before preparation and when binding the final paint.
    pub(super) fn page_turn_matching_held_page(
        &self,
        idx: usize,
        transform: &DisplayedImageTransform,
        painter: &egui::Painter,
        underlay: &FsBgStyle,
        live: bool,
    ) -> Option<&PreparedPagedPage> {
        if self.settings.page_turn_animation_enabled && !live {
            return None;
        }
        let incoming = match &self.page_turn_presentation.state {
            PresentationState::Turning { incoming, .. }
            | PresentationState::Completing { incoming, .. } => incoming,
            _ => return None,
        };
        if self.page_turn_held_resource(idx).is_none() {
            return None;
        }
        let Some(old) = incoming.pages.iter().find(|old| old.occurrence.idx == idx) else {
            return None;
        };
        let a = &old.transform;
        let b = transform;
        // Only raster quality/layout metadata may change during the frozen turn.
        // A real viewport/view change remains ordinary cancellation/rebinding.
        if !same_page_turn_view(a, b)
            || !incoming.binding.matches_prepare_policy(self)
            || old.painter.clip_rect() != painter.clip_rect()
            || !same_underlay(&old.underlay, underlay)
        {
            return None;
        }
        Some(old)
    }

    /// The final binding choice, also queried before proposing a draw-time pan.
    /// Keep the held-view and material checks in one place: changing pan first
    /// would otherwise change which immutable presentation owns this frame.
    pub(super) fn page_turn_prepared_held_page(
        &self,
        page: &PreparedPagedPage,
    ) -> Option<&PreparedPagedPage> {
        let old = self.page_turn_matching_held_page(
            page.occurrence.idx,
            &page.transform,
            &page.painter,
            &page.underlay,
            page.live,
        )?;
        if old.occurrence != page.occurrence || old.crop != page.crop {
            return None;
        }
        // Native reuse was already validated by the shared prepare boundary.
        // Do not revive a rejected Native after its ordinary fallback prepared.
        if old.resource.lanczos_output().is_some()
            && old.resource.paint_texture_id() != page.resource.paint_texture_id()
        {
            return None;
        }
        Some(old)
    }

    pub(super) fn page_turn_bind_prepared(&self, page: PreparedPagedPage) -> PreparedPagedPage {
        if !self.page_turn_allowed_with_display_mirror() {
            return page;
        }
        let Some(old) = self.page_turn_prepared_held_page(&page) else {
            return page;
        };
        PreparedPagedPage {
            painter: page.painter,
            ..old.clone()
        }
    }

    /// Coverage is one input to the shared prepare/reuse decision, not permission
    /// to draw a Native allocation after a view or cache-key mismatch.
    pub(super) fn page_turn_material_covers_transform(
        &self,
        resource: &crate::gpu_lanczos::FullscreenPaintPayload,
        transform: &DisplayedImageTransform,
    ) -> bool {
        if resource.source_texture().is_some() {
            return true;
        }
        resource.visible_source_uv_rect().is_none_or(|roi| {
            let Some(coverage) = resource.source_coverage().source_uv_rect() else {
                return false;
            };
            let requested = coverage.intersect(transform.uv_rect);
            if requested.width() <= 0.0 || requested.height() <= 0.0 {
                return true;
            }
            let uv = [
                requested.left_top(),
                requested.right_top(),
                requested.right_bottom(),
                requested.left_bottom(),
            ]
            .map(|p| {
                egui::pos2(
                    (p.x - coverage.left()) / coverage.width(),
                    (p.y - coverage.top()) / coverage.height(),
                )
            });
            canonical_roi_uv(uv, roi, resource.size()).is_ok()
        })
    }

    /// Called only at accepted Sequential navigation, before opening/mutating the target.
    #[cfg(test)]
    pub(super) fn offer_page_turn(&mut self, ctx: &egui::Context, target: usize, forward: bool) {
        self.offer_page_turn_with_operation(ctx, target, forward, None);
    }

    pub(super) fn offer_page_turn_with_operation(
        &mut self,
        ctx: &egui::Context,
        target: usize,
        forward: bool,
        operation: Option<ViewerOperationId>,
    ) {
        if !self.settings.page_turn_animation_enabled {
            return;
        }
        if operation.is_some_and(|id| {
            !self
                .page_turn_presentation
                .transaction
                .facts
                .iter()
                .any(|f| f.operation_id == id)
        }) {
            self.page_turn_excluded_navigation_with_operation(
                ctx,
                "missing_operation_fact",
                operation,
            );
            return;
        }
        let Some(fact) = self.page_turn_presentation.take_candidate() else {
            let reason = self
                .page_turn_presentation
                .transaction
                .facts
                .first()
                .map_or("missing_operation_fact", |fact| match fact.phase {
                    OperationPhase::Press => "superseded_animation",
                    OperationPhase::Repeat => "repeat_operation",
                    OperationPhase::Continuous => "continuous_operation",
                });
            self.page_turn_excluded_navigation_with_operation(ctx, reason, operation);
            return;
        };
        if self
            .items
            .get(target)
            .is_some_and(|item| matches!(item, GridItem::Video { .. } | GridItem::Audio { .. }))
        {
            emit(
                &fact,
                self.settings.page_turn_animation_style,
                "skip",
                "stage1_media_target",
                &[],
            );
            return;
        }
        if self.viewer_unit_mode().is_split()
            || self.fullscreen_page_slice != crate::page_split::PageSlice::Full
        {
            emit(
                &fact,
                self.settings.page_turn_animation_style,
                "skip",
                "stage1_split_step",
                &[],
            );
            return;
        }
        if !self.page_turn_view_eligible(target) || self.page_turn_loupe_hold(ctx) {
            emit(
                &fact,
                self.settings.page_turn_animation_style,
                "skip",
                "ineligible_view",
                &[],
            );
            return;
        }
        let duration = Duration::from_millis(
            self.settings
                .page_turn_animation_duration_ms
                .clamp(100, 600) as u64,
        );
        if matches!(fact.operation_id, ViewerOperationId::Slideshow(_))
            && !slideshow_interval_allows_turn(duration, self.slideshow_interval_duration())
        {
            emit(
                &fact,
                self.settings.page_turn_animation_style,
                "skip",
                "slideshow_interval_shorter_than_duration",
                &[],
            );
            return;
        }
        let composition = self.spread_display_composition_for_anchor(target);
        let occurrences = composition.pages_in_screen_order(self.viewer_unit_mode());
        // Composition permission belongs to the ordinary presentation owner.
        // A turn cannot select or pin a cached Hidden/Checking companion, or
        // reinterpret a partially permitted unit as the full incoming paper.
        let demand = composition
            .presentation_demand(self.viewer_unit_mode(), crate::page_split::PageSlice::Full);
        if !matches!(
            self.book_presentation_target_allowed(&demand),
            crate::book_composition::PresentationDecision::Allowed(allowed)
                if allowed.len() == demand.len() && allowed.iter().all(|allowed| *allowed)
        ) {
            emit(
                &fact,
                self.settings.page_turn_animation_style,
                "skip",
                "book_presentation_not_fully_allowed",
                &[],
            );
            return;
        }
        if let Some(reason) = stage_one_shape_reason(
            self.viewer_unit_mode(),
            occurrences.iter().copied(),
            composition.singleton_placement.has_white_companion(),
        ) {
            emit(
                &fact,
                self.settings.page_turn_animation_style,
                "skip",
                reason,
                &[],
            );
            return;
        }
        let material_view = if occurrences.len() == 2 {
            crate::material_display_basis::MaterialDisplayView::Spread
        } else {
            crate::material_display_basis::MaterialDisplayView::Single
        };
        let mut ready_sources = Vec::with_capacity(occurrences.len());
        for occurrence in occurrences {
            if !self.page_turn_view_eligible(occurrence.idx) {
                emit(
                    &fact,
                    self.settings.page_turn_animation_style,
                    "skip",
                    "ineligible_companion",
                    &[],
                );
                return;
            }
            let Some((resource, quality)) = self.page_turn_resident_source(occurrence.idx) else {
                emit(
                    &fact,
                    self.settings.page_turn_animation_style,
                    "skip",
                    "no_displayable_source_at_accept",
                    &[
                        ("idx", crate::perf_value!(occurrence.idx)),
                        (
                            "sub_check",
                            crate::perf_value!(if self
                                .colorize_display_requires_final_effect(occurrence.idx)
                            {
                                "faithful_effect_not_resident"
                            } else {
                                "no_resident_texture"
                            }),
                        ),
                    ],
                );
                return;
            };
            let source_mipmapped = ctx
                .tex_manager()
                .read()
                .meta(resource.source_texture_id())
                .is_some_and(|meta| meta.options.mipmap_mode.is_some());
            let resource = self.fullscreen_paint_payload_for_resource(occurrence.idx, resource);
            // A held source must be drawable under the current fit policy. In
            // particular, legacy thumbnails may have a usable sampler but lack
            // the source/PDF metadata required by Specified Scale. Reject before
            // pinning so later producer metadata can become the ordinary source.
            if let Err(reason) = self.fs_material_fit_input(
                self.effective_fullscreen_fit_mode(),
                &resource,
                material_view,
            ) {
                emit(
                    &fact,
                    self.settings.page_turn_animation_style,
                    "skip",
                    "fit_basis_unavailable",
                    &[
                        ("idx", crate::perf_value!(occurrence.idx)),
                        ("basis_unavailable", crate::perf_value!(reason)),
                    ],
                );
                return;
            }
            ready_sources.push(AcceptedSource {
                occurrence,
                resource,
                source_mipmapped,
                quality,
            });
        }
        let Some(binding) = self.page_turn_unit_binding(target) else {
            return;
        };
        let ready_sources = Arc::new(AcceptedSources(ready_sources, binding));
        emit(
            &fact,
            self.settings.page_turn_animation_style,
            "opportunity",
            "ready_at_accept",
            &[
                ("target", crate::perf_value!(target)),
                ("resolved_forward", crate::perf_value!(forward)),
            ],
        );
        let old = std::mem::replace(
            &mut self.page_turn_presentation.state,
            PresentationState::Inactive,
        );
        let PresentationState::Flat(outgoing) = old else {
            self.page_turn_presentation.state = old;
            emit(
                &fact,
                self.settings.page_turn_animation_style,
                "skip",
                "no_outgoing_paint",
                &[],
            );
            return;
        };
        // Geometry may legitimately have different gutters (Pair <-> landscape).
        // Its saved content must still belong to the current settings at acceptance,
        // before any pin reservation; a settings change can precede the next paint.
        if outgoing.content.len() != outgoing.pages.len()
            || outgoing
                .content
                .iter()
                .zip(&outgoing.pages)
                .any(|(saved, page)| *saved != self.page_turn_content(page.occurrence.idx))
        {
            emit(
                &fact,
                self.settings.page_turn_animation_style,
                "skip",
                "outgoing_content_changed",
                &[(
                    "sub_check",
                    crate::perf_value!(if outgoing
                        .content
                        .iter()
                        .any(|saved| saved.gap != self.settings.spread_page_gap_px)
                    {
                        "gap_setting_changed"
                    } else {
                        "page_content_changed"
                    }),
                )],
            );
            self.page_turn_presentation.state = PresentationState::Flat(outgoing);
            return;
        }
        if let Some(reason) = stage_one_shape_reason(
            outgoing.mode,
            outgoing.pages.iter().map(|p| p.occurrence),
            outgoing.white.is_some(),
        ) {
            emit(
                &fact,
                self.settings.page_turn_animation_style,
                "skip",
                reason,
                &[],
            );
            self.page_turn_presentation.state = PresentationState::Flat(outgoing);
            return;
        }
        let bytes = outgoing.retained_bytes();
        let budget = page_turn_budget(self, ctx);
        let resident_bytes = self.vram_accounting_snapshot().total_bytes();
        let pin_bytes = {
            let mut accountant = crate::vram_budget::VramAccountant::default();
            self.page_turn_leases.account_reserved(&mut accountant);
            outgoing.account(&mut accountant);
            ready_sources.account(&mut accountant);
            accountant.finish().total_bytes()
        };
        let limit = page_turn_pin_limit(budget);
        if budget.pool_bytes.is_some_and(|cap| resident_bytes > cap) {
            emit(
                &fact,
                self.settings.page_turn_animation_style,
                "skip",
                "memory_pressure",
                &[
                    ("resident_bytes", crate::perf_value!(resident_bytes)),
                    ("pin_bytes", crate::perf_value!(pin_bytes)),
                ],
            );
            self.page_turn_presentation.state = PresentationState::Flat(outgoing);
            return;
        }
        if pin_bytes > limit {
            emit(
                &fact,
                self.settings.page_turn_animation_style,
                "skip",
                "pin_budget",
                &[
                    ("retain_bytes", crate::perf_value!(bytes)),
                    ("resident_bytes", crate::perf_value!(resident_bytes)),
                    ("pin_bytes", crate::perf_value!(pin_bytes)),
                    ("pin_limit_bytes", crate::perf_value!(limit)),
                    ("outgoing_materials", outgoing.material_diagnostics()),
                    ("incoming_inputs", ready_sources.diagnostics()),
                    (
                        "fullscreen_budget_bytes",
                        crate::perf_value!(budget.fullscreen_bytes),
                    ),
                    ("pool_budget_bytes", crate::perf_value!(budget.pool_bytes)),
                    (
                        "pin_limit_policy",
                        crate::perf_value!("fullscreen_tenth_or_unlimited_1gib"),
                    ),
                ],
            );
            self.page_turn_presentation.state = PresentationState::Flat(outgoing);
            return;
        }
        outgoing.reserved_bytes.store(bytes, Ordering::Relaxed);
        self.page_turn_leases
            .sources
            .retain(|sources| sources.strong_count() != 0);
        self.page_turn_leases
            .sources
            .push(Arc::downgrade(&ready_sources));
        emit(
            &fact, self.settings.page_turn_animation_style,
            "offered",
            "ready_at_accept",
            &[
                ("retain_bytes", crate::perf_value!(bytes)),
                ("resident_bytes", crate::perf_value!(resident_bytes)),
                ("pin_bytes", crate::perf_value!(pin_bytes)),
                ("pin_limit_bytes", crate::perf_value!(limit)),
                ("fullscreen_budget_bytes", crate::perf_value!(budget.fullscreen_bytes)),
                ("pool_budget_bytes", crate::perf_value!(budget.pool_bytes)),
                ("pin_limit_policy", crate::perf_value!("fullscreen_tenth_or_unlimited_1gib")),
                ("accepted_quality", SafeValue::array(ready_sources.0.iter().map(|s| crate::perf_fields!("idx": s.occurrence.idx, "quality": s.quality, "size": SafeValue::array((s.resource.size()).into_iter().map(|value| crate::perf_value!(value)))).into_safe_value()))),
                ("outgoing_materials", outgoing.material_diagnostics()),
                ("incoming_inputs", ready_sources.diagnostics()),
            ],
        );
        self.note_page_turn_gpu_activity();
        self.page_turn_presentation.state = PresentationState::Offered {
            outgoing,
            offer: AcceptedOffer {
                style: self.settings.page_turn_animation_style,
                fact,
                ready_sources,
                resident_bytes,
                pin_bytes,
                accepted_at: presentation_now(),
                duration,
                forward,
                submission: Arc::new(SubmissionTracker::new(
                    fact,
                    self.settings.page_turn_animation_style,
                )),
            },
        };
        let _ = ctx;
    }

    pub(super) fn submit_paged_display_unit(
        &mut self,
        ctx: &egui::Context,
        pages: &[PreparedPagedPage],
        white: Option<(egui::Rect, egui::Rect)>,
    ) -> Option<SubmittedUnitReceipt> {
        self.submit_paged_display_unit_with_flat_crop(
            ctx,
            pages,
            white,
            FlatCropPaint::WithPage,
            false,
        )
    }

    pub(super) fn submit_paged_display_unit_with_flat_crop(
        &mut self,
        ctx: &egui::Context,
        pages: &[PreparedPagedPage],
        white: Option<(egui::Rect, egui::Rect)>,
        flat_crop: FlatCropPaint<'_>,
        normal_colorize_paint: bool,
    ) -> Option<SubmittedUnitReceipt> {
        self.submit_paged_display_unit_at_crop_phase(
            ctx,
            pages,
            white,
            flat_crop,
            normal_colorize_paint,
            presentation_now,
        )
    }

    pub(super) fn page_turn_submission_eligible(
        &self,
        ctx: &egui::Context,
        pages: &[PreparedPagedPage],
    ) -> bool {
        pages
            .iter()
            .all(|page| page.live && self.page_turn_view_eligible(page.occurrence.idx))
            && !self.page_turn_loupe_hold(ctx)
    }

    #[cfg(test)]
    fn submit_paged_display_unit_with_clock(
        &mut self,
        ctx: &egui::Context,
        pages: &[PreparedPagedPage],
        white: Option<(egui::Rect, egui::Rect)>,
        clock: impl FnOnce() -> Instant,
    ) -> Option<SubmittedUnitReceipt> {
        self.submit_paged_display_unit_at_crop_phase(
            ctx,
            pages,
            white,
            FlatCropPaint::WithPage,
            false,
            clock,
        )
    }

    fn submit_paged_display_unit_at_crop_phase(
        &mut self,
        ctx: &egui::Context,
        pages: &[PreparedPagedPage],
        white: Option<(egui::Rect, egui::Rect)>,
        mut flat_crop: FlatCropPaint<'_>,
        normal_colorize_paint: bool,
        clock: impl FnOnce() -> Instant,
    ) -> Option<SubmittedUnitReceipt> {
        if pages.is_empty() {
            self.page_turn_presentation.deactivate("no_page");
            return None;
        }
        assert!(
            pages.len() <= 2,
            "normal paged units have at most two real occurrences"
        );
        self.resolve_page_turn_layout_before_lookup();
        self.refresh_page_turn_completion_pages(ctx, pages, white);
        // OFF does no effect clock, snapshot/inventory work, geometry projection or input diagnostics.
        if !self.settings.page_turn_animation_enabled {
            for page in pages {
                paint_flat_page_at_crop_phase_then(page, &mut flat_crop, || {
                    self.paint_ai_colorize_normal_overlay(
                        page.occurrence.idx,
                        &page.resource,
                        &page.transform,
                        &page.painter,
                        normal_colorize_paint,
                    )
                });
            }
            if let Some((rect, clip)) = white {
                paint_white_companion(&pages[0].painter, rect, clip);
            }
            let completing = self.page_turn_completion_active();
            let mut receipt = flat_receipt(self.page_turn_destination(), ctx, pages, !completing);
            if let PresentationState::Completing { incoming, .. } =
                &self.page_turn_presentation.state
                && receipt.matches_flat_materials(incoming)
                && let Some(binding) =
                    self.page_turn_unit_binding(pages[0].occurrence.navigation_anchor_idx)
            {
                receipt.capture_binding(binding.with_prepared(pages, white), pages);
            }
            let event = self.page_turn_completion_event(&receipt);
            self.record_page_turn_completion_flat(&receipt);
            if completing {
                queue_submission(ctx, receipt.clone(), event);
            }
            return Some(receipt);
        }
        // `live` comes from the normal unit/source selector. Do not re-resolve,
        // prepare or mutate holdover readiness while deciding presentation.
        let eligible = self.page_turn_submission_eligible(ctx, pages);
        if !eligible {
            self.page_turn_presentation.cancel("ineligible_view");
            for page in pages {
                paint_flat_page_at_crop_phase_then(page, &mut flat_crop, || {
                    self.paint_ai_colorize_normal_overlay(
                        page.occurrence.idx,
                        &page.resource,
                        &page.transform,
                        &page.painter,
                        normal_colorize_paint,
                    )
                });
            }
            if let Some((rect, clip)) = white {
                paint_white_companion(&pages[0].painter, rect, clip);
            }
            let mut receipt = flat_receipt(self.page_turn_destination(), ctx, pages, false);
            // Preview/nonfinal/passthrough output keeps its ordinary source policy.
            // Only retained presentation materials can carry completion proof here.
            if let PresentationState::Completing { incoming, .. } =
                &self.page_turn_presentation.state
                && receipt.matches_flat_materials(incoming)
                && let Some(binding) =
                    self.page_turn_unit_binding(pages[0].occurrence.navigation_anchor_idx)
            {
                receipt.capture_binding(binding.with_prepared(pages, white), pages);
            }
            let event = self.page_turn_completion_event(&receipt);
            self.record_page_turn_completion_flat(&receipt);
            queue_submission(ctx, receipt.clone(), event);
            return Some(receipt);
        }
        let mut receipt = flat_receipt(self.page_turn_destination(), ctx, pages, false);
        let binding = self
            .page_turn_unit_binding(pages[0].occurrence.navigation_anchor_idx)?
            .with_prepared(pages, white);
        let unit = Arc::new(PaintedUnit {
            binding,
            pages: pages
                .iter()
                .map(|page| PreparedPagedPage {
                    resource: crate::gpu_lanczos::FullscreenPaintPayload::PresentationMaterial(
                        page.resource.capture_presentation(ctx),
                    ),
                    ..page.clone()
                })
                .collect(),
            white,
            reserved_bytes: Arc::new(AtomicU64::new(0)),
            evidence: receipt.accepted.clone(),
        });
        let old = std::mem::replace(
            &mut self.page_turn_presentation.state,
            PresentationState::Inactive,
        );
        let now = clock();
        let selected = match old {
            PresentationState::Offered {
                outgoing,
                mut offer,
            } => {
                let matching = outgoing.evidence.was_accepted()
                    && offer.fact.destination == unit.destination
                    && outgoing.items == unit.items
                    && outgoing.mode == unit.mode
                    && outgoing.reading_rtl == unit.reading_rtl
                    && outgoing.slice == unit.slice
                    && outgoing.binding.matches_current(self)
                    && outgoing.binding.matches_prepare_policy(self)
                    && outgoing.binding.matches_viewport_geometry(ctx)
                    && offer.ready_sources.1.matches_prepare_policy(self)
                    && offer.ready_sources.1.same_unit_content(&unit.binding)
                    && stage_one_shape_reason(
                        outgoing.mode,
                        outgoing.pages.iter().map(|page| page.occurrence),
                        outgoing.white.is_some(),
                    )
                    .is_none()
                    && stage_one_shape_reason(
                        unit.mode,
                        unit.pages.iter().map(|page| page.occurrence),
                        unit.white.is_some(),
                    )
                    .is_none()
                    && offer.ready_sources.0.len() == unit.pages.len()
                    && offer
                        .ready_sources
                        .0
                        .iter()
                        .zip(&unit.pages)
                        .all(|(source, p)| {
                            source.occurrence == p.occurrence
                                && source.resource.source_texture_id()
                                    == p.resource.source_texture_id()
                                && source.resource.source_generation()
                                    == p.resource.source_generation()
                        });
                if matching {
                    match prepare_leaf(&outgoing, &unit, offer.forward, offer.style) {
                        Ok(projection) => {
                            // Ordinary prepare has submitted its input. Transfer
                            // only the actual paint allocations into the turn;
                            // neither diagnostics nor ready handoff keep Native
                            // source handles alive for the animation duration.
                            offer.ready_sources = Arc::new(AcceptedSources(
                                offer
                                    .ready_sources
                                    .0
                                    .iter()
                                    .zip(&unit.pages)
                                    .map(|(source, page)| AcceptedSource {
                                        resource: page.resource.clone(),
                                        ..source.clone()
                                    })
                                    .collect(),
                                unit.binding.clone(),
                            ));
                            self.page_turn_leases
                                .sources
                                .push(Arc::downgrade(&offer.ready_sources));
                            // Recheck the prepared allocations, globally deduplicated.
                            let pin_bytes = self.page_turn_leases.reservation_bytes_with(&unit);
                            let budget = page_turn_budget(self, ctx);
                            let limit = page_turn_pin_limit(budget);
                            emit(
                                &offer.fact,
                                offer.style,
                                "material",
                                "prepared",
                                &[
                                    ("pin_bytes", crate::perf_value!(pin_bytes)),
                                    ("pin_limit_bytes", crate::perf_value!(limit)),
                                    ("outgoing_materials", outgoing.material_diagnostics()),
                                    ("incoming_materials", unit.material_diagnostics()),
                                ],
                            );
                            if pin_bytes > limit {
                                offer.submission.end();
                                emit(
                                    &offer.fact,
                                    offer.style,
                                    "skip",
                                    "pin_budget",
                                    &[
                                        ("sub_check", crate::perf_value!("prepared_incoming_roi")),
                                        ("pin_bytes", crate::perf_value!(pin_bytes)),
                                        ("pin_limit_bytes", crate::perf_value!(limit)),
                                        (
                                            "fullscreen_budget_bytes",
                                            crate::perf_value!(budget.fullscreen_bytes),
                                        ),
                                        (
                                            "pool_budget_bytes",
                                            crate::perf_value!(budget.pool_bytes),
                                        ),
                                        (
                                            "pin_limit_policy",
                                            crate::perf_value!(
                                                "fullscreen_tenth_or_unlimited_1gib"
                                            ),
                                        ),
                                    ],
                                );
                                PresentationState::Flat(unit.clone())
                            } else {
                                unit.reserved_bytes
                                    .store(unit.retained_bytes(), Ordering::Relaxed);
                                self.page_turn_leases.register(&unit);
                                PresentationState::Turning {
                                    outgoing,
                                    incoming: unit.clone(),
                                    offer,
                                    projection,
                                    clock: MotionClock::AwaitingAcceptedOutput,
                                }
                            }
                        }
                        Err(reason) => {
                            offer.submission.end();
                            emit_projection_failure(&offer, &outgoing, &unit, "skip", reason);
                            PresentationState::Flat(unit.clone())
                        }
                    }
                } else {
                    offer.submission.end();
                    emit(
                        &offer.fact,
                        offer.style,
                        "skip",
                        "offer_binding_or_source_mismatch",
                        &[],
                    );
                    PresentationState::Flat(unit.clone())
                }
            }
            PresentationState::Turning {
                outgoing,
                incoming,
                offer,
                projection,
                clock,
            } => {
                if outgoing.binding.matches_current(self)
                    && outgoing.binding.matches_unit_view(self)
                    && incoming.content == unit.content
                    && incoming.same_material_and_geometry(&unit)
                {
                    PresentationState::Turning {
                        outgoing,
                        incoming,
                        offer,
                        projection,
                        clock,
                    }
                } else {
                    let previous = offer.submission.end();
                    if matches!(
                        previous,
                        SubmissionStatus::Offered | SubmissionStatus::Started
                    ) {
                        emit(
                            &offer.fact,
                            offer.style,
                            if previous == SubmissionStatus::Started {
                                "cancel"
                            } else {
                                "skip"
                            },
                            "source_geometry_or_binding_changed",
                            &incoming.turn_cancel_comparison_fields(&unit, &outgoing, self),
                        );
                    }
                    PresentationState::Flat(unit.clone())
                }
            }
            PresentationState::Flat(previous) => {
                PresentationState::Flat(PaintedUnit::select_flat(previous, &unit))
            }
            PresentationState::Completing {
                incoming,
                completion,
                continuation,
                diagnostics,
            } => PresentationState::Completing {
                incoming,
                completion,
                continuation,
                diagnostics,
            },
            _ => PresentationState::Flat(unit.clone()),
        };
        let mut final_state = selected;
        let mut curl = false;
        let mut submission_event = None;
        if let PresentationState::Turning {
            outgoing,
            incoming,
            offer,
            projection: prepared,
            clock,
        } = &mut final_state
        {
            if matches!(clock, MotionClock::AwaitingAcceptedOutput)
                && let Some(start_at) = offer.submission.started_at()
            {
                *clock = MotionClock::Running { start_at };
            }
            let progress = clock.progress(now, offer.duration);
            if progress < 1.0 {
                let t0 = crate::perf::is_enabled().then(Instant::now);
                let projection = prepared
                    .project(progress, crate::perf::is_enabled())
                    .map_err(|failure| failure.sub_check());
                match projection {
                    Ok(projection) => {
                        let mesh_stats = crate::perf::is_enabled().then(|| {
                            let vertices: usize = projection
                                .meshes
                                .iter()
                                .map(|draw| draw.mesh.vertices.len())
                                .sum();
                            let indices: usize = projection
                                .meshes
                                .iter()
                                .map(|draw| draw.mesh.indices.len())
                                .sum();
                            crate::perf_fields!(
                                "vertices": vertices,
                                "triangles": indices / 3,
                                "draws": projection.meshes.len(),
                                "vertex_bytes": vertices * std::mem::size_of::<egui::epaint::Vertex>(),
                                "index_bytes": indices * std::mem::size_of::<u32>(),
                                "paint_order": SafeValue::array(projection.meshes.iter().map(|draw| mesh_paint_diagnostics(&draw.mesh, draw.clip_rect)))
                            ).into_safe_value()
                        });
                        for draw in projection.meshes {
                            let painter = unit.pages[0].painter.with_clip_rect(draw.clip_rect);
                            #[cfg(any(test, all(windows, feature = "test-script")))]
                            let page =
                                incoming
                                    .pages
                                    .iter()
                                    .chain(outgoing.pages.iter())
                                    .find(|page| {
                                        page.resource.paint_texture_id() == draw.mesh.texture_id
                                    });
                            #[cfg(test)]
                            if let Some(page) = page {
                                crate::app::paint_record_test_support::record_selected_paint_resource(&painter,&page.resource);
                            }
                            painter.add(egui::Shape::mesh(draw.mesh));
                            #[cfg(all(windows, feature = "test-script"))]
                            if let Some(page) = page {
                                crate::test_script::record_drawn_paint(
                                    &painter,
                                    &page.resource,
                                    format!("{:?}", page.transform.placement),
                                );
                            }
                        }
                        crate::gpu_lanczos::retain_owner_for_fullscreen_paint_batch(
                            &unit.pages[0].painter,
                            Arc::clone(outgoing),
                        );
                        crate::gpu_lanczos::retain_owner_for_fullscreen_paint_batch(
                            &unit.pages[0].painter,
                            Arc::clone(incoming),
                        );
                        self.page_turn_leases.register(outgoing);
                        self.page_turn_leases.register(incoming);
                        receipt.curl = true;
                        // A landscape's two projection faces share one actual
                        // source occurrence. Vacant never enters the receipt.
                        let actual_visibility = actual_page_visibility(
                            &projection.visibility,
                            receipt.pages.as_slice().len(),
                        );
                        for (i, (_, _, _, area)) in
                            receipt.pages.as_mut_slice().iter_mut().enumerate()
                        {
                            *area = actual_visibility
                                .iter()
                                .find(|v| v.occurrence == i as u64)
                                .map_or(0.0, |v| v.visible_area);
                        }
                        submission_event = Some(SubmissionEvent {
                            tracker: offer.submission.clone(),
                            fact: offer.fact,
                            kind: SubmissionKind::Curl,
                            accepted_at: offer.accepted_at,
                            projected_at: now,
                            progress,
                            retained_bytes: outgoing.reserved_bytes.load(Ordering::Relaxed),
                            mesh_ms: t0.map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0),
                            silhouette_visibility_ms: projection.cost.silhouette_visibility_ms,
                            tessellation_ms: projection.cost.tessellation_ms,
                            outer_mask_ms: projection.cost.outer_mask_cpu_ms,
                            visible_pages: actual_visibility.iter().fold(0, |mask, v| if v.fraction() >= 0.05 && v.short_edge >= 8.0 { mask | (1 << v.occurrence) } else { mask }),
                            proof: crate::perf::is_enabled()
                                .then(||crate::perf_fields!(
                                    "recipe": if offer.style == PageTurnAnimationStyle::Slide { "Slide" } else if unit.mode.is_spread() { "BookLeaf" } else if offer.forward { "SingleDeparture" } else { "SingleArrival" },
                                    "angle_degrees": projection.angle_degrees,
                                    "hinge_x": projection.hinge_x,
                                    "face": if projection.showing_back {"back"} else {"front"},
                                    "recipe_prepare_cpu_ms": prepared.prepare_cpu_ms,
                                    "mesh": mesh_stats,
                                    "static_clip_loss_fraction": projection.cost.static_clip_loss_fraction,
                                    "static_support_loss_fraction": projection.cost.static_support_loss_fraction,
                                    "visible": SafeValue::array(actual_visibility.iter().map(|v|crate::perf_fields!("occurrence": v.occurrence, "area": v.visible_area, "fraction": v.fraction(), "short_edge": v.short_edge).into_safe_value())),
                                    "projection_faces": SafeValue::array(projection.visibility.incoming.iter().map(|v|crate::perf_fields!("face": v.occurrence, "area": v.visible_area, "fraction": v.fraction(), "short_edge": v.short_edge).into_safe_value())),
                                    "incoming": unit_diagnostics(incoming,offer),
                                    "outgoing": unit_diagnostics(outgoing,offer)
                                ).into_safe_value()),
                        });
                        curl = true;
                        ctx.request_repaint();
                    }
                    Err(reason) => {
                        let previous = offer.submission.end();
                        if matches!(
                            previous,
                            SubmissionStatus::Offered | SubmissionStatus::Started
                        ) {
                            emit_projection_failure(
                                offer,
                                outgoing,
                                incoming,
                                if previous == SubmissionStatus::Started {
                                    "cancel"
                                } else {
                                    "skip"
                                },
                                reason,
                            );
                        }
                        final_state = PresentationState::Flat(unit.clone());
                    }
                }
            } else {
                // The completion owner retains the incoming pin until its flat
                // receipt is adopted, including when another context offers.
                unit.reserved_bytes
                    .store(unit.retained_bytes(), Ordering::Relaxed);
                submission_event = Some(SubmissionEvent {
                    tracker: offer.submission.clone(),
                    fact: offer.fact,
                    kind: SubmissionKind::Canonical,
                    accepted_at: offer.accepted_at,
                    projected_at: now,
                    progress,
                    retained_bytes: 0,
                    mesh_ms: 0.0,
                    silhouette_visibility_ms: 0.0,
                    tessellation_ms: 0.0,
                    outer_mask_ms: 0.0,
                    visible_pages: (1 << unit.pages.len()) - 1,
                    proof: crate::perf::is_enabled().then(|| unit_diagnostics(incoming, offer)),
                });
                final_state = PresentationState::Completing {
                    incoming: unit.clone(),
                    completion: FlatCompletion::NeedFlat,
                    continuation: None,
                    diagnostics: CompletionDiagnostics::from_offer(offer),
                };
                // The next owning frame adopts this flat and releases the
                // presentation freeze, even if the upgrade already arrived.
                ctx.request_repaint();
            }
        }
        if !curl {
            for page in &unit.pages {
                paint_flat_page_at_crop_phase_then(page, &mut flat_crop, || {
                    self.paint_ai_colorize_normal_overlay(
                        page.occurrence.idx,
                        &page.resource,
                        &page.transform,
                        &page.painter,
                        normal_colorize_paint,
                    )
                });
            }
            if let Some((rect, clip)) = white {
                paint_white_companion(&unit.pages[0].painter, rect, clip);
            }
        }
        if !curl {
            let retained = match &final_state {
                PresentationState::Flat(unit) => unit.clone(),
                _ => unit.clone(),
            };
            self.page_turn_leases.register(&retained);
            crate::gpu_lanczos::retain_owner_for_fullscreen_paint_batch(
                &unit.pages[0].painter,
                retained,
            );
        }
        // An adopted completion can retain its old output while a new draw runs.
        // Capture this submission's geometry, never the retained completion's pose.
        receipt.capture_binding(unit.binding.clone(), &unit.pages);
        self.page_turn_presentation.state = final_state;
        if !curl {
            if submission_event.is_none() {
                submission_event = self.page_turn_completion_event(&receipt);
            }
            self.record_page_turn_completion_flat(&receipt);
        }
        if curl {
            self.note_page_turn_gpu_activity();
        }
        queue_submission(ctx, receipt.clone(), submission_event);
        Some(receipt)
    }

    fn page_turn_completion_event(
        &self,
        receipt: &SubmittedUnitReceipt,
    ) -> Option<SubmissionEvent> {
        let PresentationState::Completing {
            incoming,
            diagnostics,
            ..
        } = &self.page_turn_presentation.state
        else {
            return None;
        };
        if !receipt.matches_flat_unit(incoming) {
            return None;
        }
        Some(SubmissionEvent {
            tracker: {
                debug_assert_eq!(diagnostics.style, diagnostics.tracker.style);
                diagnostics.tracker.clone()
            },
            fact: diagnostics.fact,
            kind: SubmissionKind::Canonical,
            accepted_at: diagnostics.accepted_at,
            projected_at: presentation_now(),
            progress: 1.0,
            retained_bytes: 0,
            mesh_ms: 0.0,
            silhouette_visibility_ms: 0.0,
            tessellation_ms: 0.0,
            outer_mask_ms: 0.0,
            visible_pages: (1 << incoming.pages.len()) - 1,
            proof: None,
        })
    }

    /// The receipt binds the actual normal output, not a stale native ROI from
    /// the canceled pose. A resize/fit change can replace that output while the
    /// logical target and immutable source are unchanged.
    fn refresh_page_turn_completion_pages(
        &mut self,
        ctx: &egui::Context,
        pages: &[PreparedPagedPage],
        white: Option<(egui::Rect, egui::Rect)>,
    ) {
        let PresentationState::Completing {
            incoming,
            completion,
            ..
        } = &self.page_turn_presentation.state
        else {
            return;
        };
        // Adoption completes this flat obligation. As in the base, a later resize
        // does not reopen it before the pre-draw continuation commit (design r5).
        if matches!(completion, FlatCompletion::Submitted(receipt) if receipt.was_accepted()) {
            return;
        }
        let Some(binding) = self.page_turn_unit_binding(incoming.binding.layout.anchor) else {
            self.page_turn_presentation
                .deactivate("completion_binding_unavailable");
            return;
        };
        if !incoming.binding.same_unit_content(&binding)
            || incoming.pages.len() != pages.len()
            || !incoming.pages.iter().zip(pages).all(|(old, new)| {
                old.occurrence == new.occurrence
                    && old.resource.source_texture_id() == new.resource.source_texture_id()
                    && old.resource.source_generation() == new.resource.source_generation()
            })
        {
            self.page_turn_presentation
                .deactivate("completion_source_or_configuration_changed");
            return;
        }
        let fresh = Arc::new(PaintedUnit {
            binding: binding.with_prepared(pages, white),
            pages: pages
                .iter()
                .map(|page| PreparedPagedPage {
                    resource: crate::gpu_lanczos::FullscreenPaintPayload::PresentationMaterial(
                        page.resource.capture_presentation(ctx),
                    ),
                    ..page.clone()
                })
                .collect(),
            white,
            ..(**incoming).clone()
        });
        if incoming.same_material_and_geometry(&fresh) {
            return;
        }
        // OFF also retains the source through canonical adoption. Geometry
        // rebinding replaces the Arc, so keep its weak global inventory binding.
        self.page_turn_leases.register(&fresh);
        if let PresentationState::Completing {
            incoming,
            completion,
            ..
        } = &mut self.page_turn_presentation.state
        {
            *incoming = fresh;
            *completion = FlatCompletion::NeedFlat;
        }
    }
}

fn paint_white_companion(painter: &egui::Painter, rect: egui::Rect, clip: egui::Rect) {
    let painter = painter.with_clip_rect(clip);
    #[cfg(test)]
    crate::app::paint_record_test_support::record_white_companion_paint(&painter, rect);
    painter.rect_filled(rect, 0.0, egui::Color32::WHITE);
}

fn prepared_page_crop(
    page: &PreparedPagedPage,
) -> Option<crate::page_turn_animation::PageCropPaint> {
    page.crop.map(|crop| page_crop_paint(&page.transform, crop))
}

fn page_crop_paint(
    transform: &DisplayedImageTransform,
    crop: crate::export_crop::CropSettings,
) -> crate::page_turn_animation::PageCropPaint {
    let size = crop.valid_source_size().unwrap_or([
        transform.source_size.x.max(1.0) as usize,
        transform.source_size.y.max(1.0) as usize,
    ]);
    let full = crate::ui_crop::crop_corners(
        transform,
        size,
        crate::export_crop::CropRect::full(size[0], size[1]),
    );
    let corners =
        crate::ui_crop::crop_corners(transform, size, crop.rect.sanitized(size[0], size[1]));
    crate::page_turn_animation::PageCropPaint::from_screen_corners(
        full,
        corners,
        transform.paint_rect,
    )
}

/// A flat image and a prepared comparison composite use the same crop owner.
/// The composite supplies its actual transform, without creating a second page
/// resource or adding crop to the compared pixels.
pub(super) fn paint_flat_crop(
    painter: &egui::Painter,
    transform: &DisplayedImageTransform,
    crop: crate::export_crop::CropSettings,
) {
    paint_projection_meshes(
        painter,
        crate::page_turn_animation::project_flat_crop(
            transform.paint_rect,
            painter.clip_rect().intersect(transform.viewport_rect),
            &transform.paint_quad().positions,
            page_crop_paint(transform, crop),
        ),
    );
}

/// A paint phase, not presentation state: binding/snapshots always retain crop.
/// Curl projects it on each face; ordinary flat paint composes it after canvas
/// overlays through the same crop owner.
pub(super) enum FlatCropPaint<'a> {
    WithPage,
    AfterCanvas(&'a mut FlatCrop),
}

/// Frame-local paint value from the actual bound flat page. It never owns a
/// resource, request or presentation state, and curl never produces this value.
#[derive(Default)]
pub(super) enum FlatCrop {
    #[default]
    None,
    Bound {
        painter: egui::Painter,
        transform: DisplayedImageTransform,
        crop: crate::export_crop::CropSettings,
    },
}

impl FlatCrop {
    pub(super) fn paint(self) {
        if let Self::Bound {
            painter,
            transform,
            crop,
        } = self
        {
            paint_flat_crop(&painter, &transform, crop);
        }
    }
}

/// The ordinary page owner may paint its entry-owned colour transition after
/// the image, before crop/UI adornments. Auxiliary painters keep the empty hook.
pub(super) fn paint_flat_page_at_crop_phase_then(
    page: &PreparedPagedPage,
    phase: &mut FlatCropPaint<'_>,
    after_image: impl FnOnce(),
) {
    paint_image_underlay(&page.painter, page.transform.paint_quad(), &page.underlay);
    #[cfg(test)]
    crate::app::paint_record_test_support::record_selected_paint_resource(
        &page.painter,
        &page.resource,
    );
    page.resource
        .paint_texture(&page.transform, &page.painter, egui::Color32::WHITE);
    after_image();
    #[cfg(all(windows, feature = "test-script"))]
    crate::test_script::record_drawn_paint(
        &page.painter,
        &page.resource,
        format!("{:?}", page.transform.placement),
    );
    if let Some(crop) = page.crop {
        match phase {
            FlatCropPaint::WithPage => paint_flat_crop(&page.painter, &page.transform, crop),
            FlatCropPaint::AfterCanvas(output) => {
                **output = FlatCrop::Bound {
                    painter: page.painter.clone(),
                    transform: page.transform,
                    crop,
                };
            }
        }
    }
    page.resource.retain_native_output_for_paint(&page.painter);
}

fn paint_projection_meshes(
    painter: &egui::Painter,
    meshes: Vec<crate::page_turn_animation::ProjectedMesh>,
) {
    for draw in meshes {
        painter
            .with_clip_rect(draw.clip_rect)
            .add(egui::Shape::mesh(draw.mesh));
    }
}

#[cfg(test)]
pub(super) fn paint_projection_for_test(
    painter: &egui::Painter,
    outgoing: &crate::page_turn_animation::CanonicalUnit,
    incoming: &crate::page_turn_animation::CanonicalUnit,
    direction: crate::page_turn_animation::TurnDirection,
    progress: f32,
) -> Result<
    crate::page_turn_animation::VisibilityReceipt,
    crate::page_turn_animation::ProjectionFailure,
> {
    let projection =
        crate::page_turn_animation::project_turn(outgoing, incoming, direction, progress)?;
    paint_projection_meshes(painter, projection.meshes);
    Ok(projection.visibility)
}

fn flat_receipt(
    destination: PresentationDestination,
    ctx: &egui::Context,
    pages: &[PreparedPagedPage],
    accepted: bool,
) -> SubmittedUnitReceipt {
    SubmittedUnitReceipt {
        binding: SubmittedContentBinding::Ordinary,
        destination,
        frame: ctx.cumulative_frame_nr(),
        pass: ctx.cumulative_pass_nr(),
        accepted: if accepted {
            AcceptanceEvidence::Immediate
        } else {
            AcceptanceEvidence::Deferred(Arc::new(AtomicBool::new(false)))
        },
        curl: false,
        pages: {
            let entry = |p: &PreparedPagedPage| {
                (
                    p.occurrence,
                    p.resource.source_texture_id(),
                    p.resource.paint_texture_id(),
                    visible_rect_area(p.transform.paint_rect.intersect(p.painter.clip_rect())),
                )
            };
            match pages {
                [page] => ReceiptPages::Single(entry(page)),
                [left, right] => ReceiptPages::Spread([entry(left), entry(right)]),
                _ => unreachable!("normal paged units have one or two actual occurrences"),
            }
        },
    }
}

fn visible_rect_area(rect: egui::Rect) -> f32 {
    if rect.width() > 0.0 && rect.height() > 0.0 && rect.is_finite() {
        rect.area()
    } else {
        0.0
    }
}

fn slideshow_interval_allows_turn(duration: Duration, interval: Duration) -> bool {
    duration <= interval
}

/// Ordinary full-page windows, real pairs and normalized spread singletons.
/// This boundary is about composition, never a guess from fitted aspect ratios.
fn stage_one_shape_reason(
    mode: SpreadMode,
    occurrences: impl IntoIterator<Item = SpreadPageOccurrence>,
    white: bool,
) -> Option<&'static str> {
    let mut real_pages = 0;
    let mut navigation = None;
    let mut cover = None;
    let mut navigation_count = 0;
    let mut cover_count = 0;
    for page in occurrences {
        real_pages += 1;
        match page.role {
            SpreadPageRole::Navigation => {
                navigation_count += 1;
                navigation = Some(page);
            }
            SpreadPageRole::FrontCoverSupplement => {
                cover_count += 1;
                cover = Some(page);
            }
        }
    }
    // A supplemented terminal unit keeps its single navigation anchor, but its
    // two real presentation occurrences are an ordinary pair. Prove the roles
    // and anchor here for both incoming composition and retained outgoing paint.
    let cover_pair = mode.has_cover()
        && real_pages == 2
        && navigation_count == 1
        && cover_count == 1
        && navigation.zip(cover).is_some_and(|(navigation, cover)| {
            navigation.idx == navigation.navigation_anchor_idx
                && cover.navigation_anchor_idx == navigation.navigation_anchor_idx
                && cover.idx != navigation.idx
        });
    if mode.is_split() {
        Some("stage1_split_step")
    } else if (white
        && !(mode.is_spread() && real_pages == 1 && navigation_count == 1 && cover_count == 0))
        || (cover_count != 0 && !cover_pair)
    {
        Some("stage1_cover_or_single_companion")
    } else if !(1..=2).contains(&real_pages) {
        Some("invalid_actual_page_count")
    } else if !mode.is_spread() && mode != SpreadMode::Single {
        Some("stage1_unsupported_flow")
    } else {
        None
    }
}
fn rect_diagnostics(rect: egui::Rect) -> SafeValue {
    SafeValue::array(
        [rect.min.x, rect.min.y, rect.max.x, rect.max.y]
            .into_iter()
            .map(|value| crate::perf_value!(value)),
    )
}

// These summaries inspect the submitted data without tessellating a second time
// or retaining any additional texture, material, receipt, or presentation state.
fn mesh_paint_diagnostics(mesh: &egui::Mesh, clip: egui::Rect) -> SafeValue {
    let bounds = |uv: bool| {
        mesh.vertices
            .iter()
            .fold(egui::Rect::NOTHING, |bounds, vertex| {
                let point = if uv { vertex.uv } else { vertex.pos };
                bounds.union(egui::Rect::from_min_max(point, point))
            })
    };
    crate::perf_fields!(
        "kind": "mesh",
        "texture_id": crate::log_words::texture_id(mesh.texture_id),
        "rect": rect_diagnostics(bounds(false)),
        "uv_rect": rect_diagnostics(bounds(true)),
        "clip_rect": rect_diagnostics(clip),
        "vertices": mesh.vertices.len(),
        "triangles": mesh.indices.len()/3,
        "alpha_range": SafeValue::array([mesh.vertices.iter().map(|v|v.color.a()).min(),mesh.vertices.iter().map(|v|v.color.a()).max()].into_iter().map(|value| crate::perf_value!(value))),
        "black": !mesh.vertices.is_empty() && mesh.vertices.iter().all(|v|v.color == egui::Color32::BLACK)
    ).into_safe_value()
}
fn output_paint_diagnostics(shapes: &[egui::epaint::ClippedShape]) -> Vec<SafeValue> {
    fn visit(shape: &egui::Shape, clip: egui::Rect, result: &mut Vec<SafeValue>) {
        match shape {
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    visit(shape, clip, result);
                }
            }
            egui::Shape::Mesh(mesh) => result.push(mesh_paint_diagnostics(mesh, clip)),
            egui::Shape::Rect(rect) => result.push(crate::perf_fields!("kind": "rect", "rect": rect_diagnostics(rect.rect), "clip_rect": rect_diagnostics(clip), "fill": SafeValue::array((rect.fill.to_array()).into_iter().map(|value| crate::perf_value!(value)))).into_safe_value()),
            egui::Shape::Noop | egui::Shape::Callback(_) => {}
            _ => result.push(crate::perf_fields!("kind": "other", "rect": rect_diagnostics(shape.visual_bounding_rect()), "clip_rect": rect_diagnostics(clip)).into_safe_value()),
        }
    }
    let mut result = Vec::new();
    for shape in shapes {
        visit(&shape.shape, shape.clip_rect, &mut result);
    }
    result
}

fn unit_diagnostics(unit: &PaintedUnit, offer: &AcceptedOffer) -> SafeValue {
    crate::perf_fields!(
        "items_generation": unit.items,
        "resident_bytes_at_accept": offer.resident_bytes,
        "global_pin_bytes_at_accept": offer.pin_bytes,
        "expected_sources": SafeValue::array(offer.ready_sources.0.iter().map(|s|crate::perf_fields!(
        "idx": s.occurrence.idx,
        "source_texture_id": crate::log_words::texture_id(s.resource.source_texture_id()),
        "quality": s.quality,
        "source_generation": s.resource.source_generation().map(|g|crate::perf_fields!("items": g.items, "input": g.input).into_safe_value())
    ).into_safe_value())),
        "style": style_name(offer.style),
        "reading_rtl": unit.reading_rtl,
        "forward": offer.forward,
        "duration_ms": offer.duration.as_millis() as u64,
        "mode": unit.mode,
        "slice": unit.slice,
        "projection_shape": if unit.mode.is_spread() && unit.pages.len()==1 { if displayed_landscape(&unit.pages[0].transform) { "landscape_halves" } else { "real_and_vacant" } } else { "ordinary" },
        "pages": SafeValue::array(unit.pages.iter().map(|page|{
            let resource=&page.resource;
            let uv=canonical_source_uv(&page.transform);
            crate::perf_fields!(
                "idx": page.occurrence.idx,
                "role": page.occurrence.role,
                "navigation_anchor_idx": page.occurrence.navigation_anchor_idx,
                "source_texture_id": crate::log_words::texture_id(resource.source_texture_id()),
                "native_texture_id": crate::log_words::texture_id(resource.paint_texture_id()),
                "source_size": SafeValue::array((resource.size()).into_iter().map(|value| crate::perf_value!(value))),
                "native_size": SafeValue::array((resource.lanczos_output().map_or(resource.size(),|o|o.size())).into_iter().map(|value| crate::perf_value!(value))),
                "source_generation": resource.source_generation().map(|g|crate::perf_fields!("items": g.items, "input": g.input).into_safe_value()),
                "visible_source_roi": resource.visible_source_uv_rect().map(rect_diagnostics),
                "canonical_rect": rect_diagnostics(page.transform.paint_rect),
                "clip_rect": rect_diagnostics(page.painter.clip_rect()),
                "effective_projection_clip": rect_diagnostics(page.painter.clip_rect().intersect(page.transform.viewport_rect)),
                "normal_layout_spine": page.spine.map(|(h, g)|crate::perf_fields!("hinge_x": h, "gutter_width": g).into_safe_value()),
                "viewport_rect": rect_diagnostics(page.transform.viewport_rect),
                "pixels_per_point": page.transform.pixels_per_point,
                "uv": SafeValue::array(uv.into_iter().map(|p| SafeValue::array([p.x,p.y].into_iter().map(|value| crate::perf_value!(value))))),
                "quality": "normal_selected_processed_resource"
            ).into_safe_value()
        }))
    ).into_safe_value()
}

fn emit_projection_failure(
    offer: &AcceptedOffer,
    outgoing: &PaintedUnit,
    incoming: &PaintedUnit,
    kind: &'static str,
    reason: &'static str,
) {
    if !crate::perf::is_enabled() {
        // Keep the light event observable by handler tests without constructing
        // geometry diagnostics or enabling the process-wide perf logger.
        emit(
            &offer.fact,
            offer.style,
            kind,
            "geometry_visibility_or_roi",
            &[("sub_check", crate::perf_value!(reason))],
        );
        return;
    }
    let loss = canonical_unit(outgoing)
        .ok()
        .zip(canonical_unit(incoming).ok())
        .map(|(old, new)| {
            crate::page_turn_animation::static_surface_loss(
                &old,
                &new,
                crate::page_turn_animation::TurnDirection {
                    reading_rtl: incoming.reading_rtl,
                    forward: offer.forward,
                },
            )
        });
    emit(
        &offer.fact,
        offer.style,
        kind,
        "geometry_visibility_or_roi",
        &[
            ("sub_check", crate::perf_value!(reason)),
            (
                "geometry",
                crate::perf_fields!(
                    "outgoing": unit_diagnostics(outgoing, offer),
                    "incoming": unit_diagnostics(incoming, offer),
                    "max_static_clip_loss_fraction": loss.map(|l|l.static_clip_loss_fraction),
                    "max_static_support_loss_fraction": loss.map(|l|l.static_support_loss_fraction),
                    "static_clip_loss_surface": loss.map(|l|l.static_clip_loss_surface),
                    "static_clip_loss_hinge": loss.map(|l|l.static_clip_loss_hinge),
                    "static_support_loss_surface": loss.map(|l|l.static_support_loss_surface),
                    "static_support_loss_hinge": loss.map(|l|l.static_support_loss_hinge)
                )
                .into_safe_value(),
            ),
        ],
    );
}

fn queue_submission(
    ctx: &egui::Context,
    receipt: SubmittedUnitReceipt,
    event: Option<SubmissionEvent>,
) {
    ctx.with_plugin(|plugin: &mut SubmissionPlugin| {
        plugin
            .pending
            .insert(ctx.viewport_id(), PendingSubmission { receipt, event });
    });
}

fn canonical_source_uv(transform: &DisplayedImageTransform) -> [egui::Pos2; 4] {
    [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(u, v)| {
        let (s, t) = crate::displayed_image_transform::inverse_uv(transform.rotation, u, v);
        egui::pos2(
            transform.uv_rect.left() + s * transform.uv_rect.width(),
            transform.uv_rect.top() + t * transform.uv_rect.height(),
        )
    })
}

fn canonical_unit(
    unit: &PaintedUnit,
) -> Result<crate::page_turn_animation::CanonicalUnit, &'static str> {
    use crate::page_turn_animation::*;
    let mut pages = Vec::new();
    for (i, page) in unit.pages.iter().enumerate() {
        if page.spine != unit.pages[0].spine {
            return Err("mixed_normal_layout_spine");
        }
        if page.transform.pixels_per_point != unit.pages[0].transform.pixels_per_point {
            return Err("mixed_destination_pixel_scale");
        }
        if page.transform.free_rotation_rad.abs() > TRANSFORM_EPSILON {
            return Err("free_rotation");
        }
        let quad = page.transform.paint_quad();
        let material = canonical_page_material(page)?;
        let underlay = match &page.underlay {
            FsBgStyle::Solid(color) => PageMaterial::Blank { color: *color },
            FsBgStyle::Checker(tex) => PageMaterial::Texture {
                texture_id: tex.id(),
                uv: checker_quad_uvs(quad.local_size),
                available_uv: egui::Rect::from_min_max(
                    egui::Pos2::ZERO,
                    egui::pos2(
                        quad.local_size.x / CHECKER_TILE_PX,
                        quad.local_size.y / CHECKER_TILE_PX,
                    ),
                ),
            },
        };
        pages.push(CanonicalPage {
            occurrence: Some(i as u64),
            rect: page.transform.paint_rect,
            // Painter scissor depends on whether this page has trim. The actual
            // image destination remains the transform viewport for both pages.
            // Intersect them before comparing/projecting destinations, rather
            // than mistaking optional trim clipping for a viewport change.
            clip_rect: page
                .painter
                .clip_rect()
                .intersect(page.transform.viewport_rect),
            material,
            underlay: Some(underlay),
            crop: prepared_page_crop(page),
        });
    }
    if let Some((rect, clip_rect)) = unit.white {
        pages.push(CanonicalPage {
            occurrence: None,
            rect,
            // Match the ordinary white paint's effective scissor. The stored
            // companion clip alone need not include the UI painter's clip.
            clip_rect: clip_rect
                .intersect(unit.pages[0].painter.clip_rect())
                .intersect(unit.pages[0].transform.viewport_rect),
            material: PageMaterial::Blank {
                color: egui::Color32::WHITE,
            },
            underlay: None,
            crop: None,
        });
        pages.sort_by(|a, b| a.rect.left().total_cmp(&b.rect.left()));
    }
    let canonical = CanonicalUnit {
        spine_x: unit.pages[0].spine.map(|(spine, _)| spine),
        gutter_width: unit.pages[0].spine.map_or(0.0, |(_, gap)| gap),
        pixels_per_point: unit.pages[0].transform.pixels_per_point,
        layout: if pages.len() == 2 {
            UnitLayout::Spread
        } else {
            UnitLayout::Single
        },
        pages,
    };
    if unit.mode.is_spread() && unit.pages.len() == 1 && unit.white.is_none() {
        let page = &unit.pages[0];
        let window = if displayed_landscape(&page.transform) {
            SpreadWindow::Landscape
        } else {
            let (side, gap) = match page.transform.placement {
                ResolvedDisplayPlacement::SingletonSpread { side, gap, .. } => (side, gap),
                ResolvedDisplayPlacement::Z {
                    singleton_side,
                    singleton_gap,
                    ..
                } => (singleton_side, singleton_gap),
                ResolvedDisplayPlacement::Normal { .. } => (SingletonSpreadPlacement::Center, 0.0),
            };
            if unit.mode.has_cover()
                && unit.binding.layout.automatic_front_cover
                && unit.binding.layout.formation
                    != SpreadDisplayUnitFormation::Singleton(
                        SpreadDisplaySingletonCause::ExplicitAlone,
                    )
            {
                let first = &unit.binding.layout;
                let cover_side = if unit.mode.is_rtl() {
                    SingletonSpreadPlacement::Left
                } else {
                    SingletonSpreadPlacement::Right
                };
                // The common builder owns formation and the normal resolver owns
                // placement. Explicit Alone has its own first-endpoint policy;
                // only an automatically formed cover needs this side proof.
                // A raw cover index can also be a supplement or a shifted unit.
                // Only the builder's real first unpaired Navigation leaf on its
                // resolved cover side establishes a physical front cover.
                if first.pages != [page.occurrence.idx]
                    || !matches!(
                        first.formation,
                        SpreadDisplayUnitFormation::Singleton(
                            SpreadDisplaySingletonCause::UnpairedSlot
                        )
                    )
                    || page.occurrence.role != SpreadPageRole::Navigation
                    || page.occurrence.navigation_anchor_idx != page.occurrence.idx
                    || side != cover_side
                {
                    return Err("cover_side_not_proven");
                }
            }
            SpreadWindow::Side {
                right: match side.side() {
                    SingletonSpreadPlacement::Right => true,
                    SingletonSpreadPlacement::Left => false,
                    _ => unit.reading_rtl,
                },
                gap: if side == SingletonSpreadPlacement::Center {
                    0.0
                } else {
                    gap
                },
            }
        };
        normalize_spread_window(canonical, window).map_err(|e| e.sub_check())
    } else {
        Ok(canonical)
    }
}

fn canonical_page_material(
    page: &PreparedPagedPage,
) -> Result<crate::page_turn_animation::PageMaterial, &'static str> {
    use crate::page_turn_animation::PageMaterial;
    let coverage = page
        .resource
        .source_coverage()
        .source_uv_rect()
        .ok_or("unknown_source_coverage")?;
    let unit = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
    if coverage == unit {
        let uv = canonical_source_uv(&page.transform);
        return Ok(PageMaterial::Texture {
            texture_id: page.resource.paint_texture_id(),
            uv: if let Some(roi) = page.resource.visible_source_uv_rect() {
                canonical_roi_uv(uv, roi, page.resource.size())?
            } else {
                uv
            },
            available_uv: unit,
        });
    }
    let requested = coverage.intersect(page.transform.uv_rect);
    // The page/underlay still constitute a presented leaf when no source
    // pixels are available for its display request. Do not make it Vacant.
    if requested.width() <= 0.0 || requested.height() <= 0.0 {
        return Ok(PageMaterial::Blank {
            color: egui::Color32::TRANSPARENT,
        });
    }
    let roi = page.resource.visible_source_uv_rect();
    if let Some(roi) = roi {
        // Native ROI must cover all requested material. Partial source
        // provenance is intentional; an incomplete prepared ROI remains an error.
        let sampler_uv = [
            requested.left_top(),
            requested.right_top(),
            requested.right_bottom(),
            requested.left_bottom(),
        ]
        .map(|p| {
            egui::pos2(
                (p.x - coverage.min.x) / coverage.width(),
                (p.y - coverage.min.y) / coverage.height(),
            )
        });
        canonical_roi_uv(sampler_uv, roi, page.resource.size())?;
    }
    let Some(material) = page.transform.material_quad(coverage, roi) else {
        return Ok(PageMaterial::Blank {
            color: egui::Color32::TRANSPARENT,
        });
    };
    let material_rect = material
        .positions
        .iter()
        .fold(egui::Rect::NOTHING, |rect, p| {
            rect.union(egui::Rect::from_min_max(*p, *p))
        });
    // The pure helper's vertices follow source-axis order. Canonical materials
    // follow screen-axis order so all four saved quarter rotations are retained.
    let uv = [
        material_rect.left_top(),
        material_rect.right_top(),
        material_rect.right_bottom(),
        material_rect.left_bottom(),
    ]
    .map(|corner| {
        let index = material
            .positions
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| a.distance_sq(corner).total_cmp(&b.distance_sq(corner)))
            .unwrap()
            .0;
        material.uv[index]
    });
    let full = page.transform.paint_rect;
    if material_rect == full {
        Ok(PageMaterial::Texture {
            texture_id: page.resource.paint_texture_id(),
            uv,
            available_uv: egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        })
    } else {
        Ok(PageMaterial::PartialTexture {
            texture_id: page.resource.paint_texture_id(),
            uv,
            domain: egui::Rect::from_min_max(
                egui::pos2(
                    (material_rect.left() - full.left()) / full.width(),
                    (material_rect.top() - full.top()) / full.height(),
                ),
                egui::pos2(
                    (material_rect.right() - full.left()) / full.width(),
                    (material_rect.bottom() - full.top()) / full.height(),
                ),
            ),
        })
    }
}

pub(super) fn canonical_roi_uv(
    uv: [egui::Pos2; 4],
    roi: egui::Rect,
    source_size: [usize; 2],
) -> Result<[egui::Pos2; 4], &'static str> {
    // Visible ROI travels through screen -> source UV and physical-texel
    // rounding before the native output retains its f32 edges. A nominally
    // full edge can therefore be one ULP inside the canonical UV (the measured
    // right edge was 0.99999994). Admit only TRANSFORM_EPSILON of one SOURCE
    // texel, independently per axis; this is not a normalized-UV/whole-pixel
    // allowance and never grows with the native output or screen dimensions.
    let tolerance = egui::vec2(
        TRANSFORM_EPSILON / source_size[0].max(1) as f32,
        TRANSFORM_EPSILON / source_size[1].max(1) as f32,
    );
    if !roi.is_finite()
        || roi.width() <= 0.0
        || roi.height() <= 0.0
        || uv.iter().any(|p| {
            !p.is_finite()
                || roi.min.x - p.x > tolerance.x
                || p.x - roi.max.x > tolerance.x
                || roi.min.y - p.y > tolerance.y
                || p.y - roi.max.y > tolerance.y
        })
    {
        return Err("partial_roi");
    }
    // Clamp to the admitted actual resource before renormalizing. Expanding
    // coverage alone would let UV1 become >1 on the native ROI texture.
    Ok(uv.map(|p| {
        let p = roi.clamp(p);
        egui::pos2(
            ((p.x - roi.min.x) / roi.width()).clamp(0.0, 1.0),
            ((p.y - roi.min.y) / roi.height()).clamp(0.0, 1.0),
        )
    }))
}

fn displayed_landscape(transform: &DisplayedImageTransform) -> bool {
    let size = transform.source_size;
    match transform.rotation {
        crate::rotation_db::Rotation::Cw90 | crate::rotation_db::Rotation::Cw270 => size.y > size.x,
        _ => size.x > size.y,
    }
}

fn actual_page_visibility(
    receipt: &crate::page_turn_animation::VisibilityReceipt,
    actual_count: usize,
) -> Vec<crate::page_turn_animation::PageVisibility> {
    let mut result: Vec<crate::page_turn_animation::PageVisibility> =
        Vec::with_capacity(actual_count);
    for face in &receipt.incoming {
        let actual = if actual_count == 1 {
            0
        } else {
            face.occurrence
        };
        if let Some(page) = result.iter_mut().find(|p| p.occurrence == actual) {
            page.visible_area += face.visible_area;
            page.canonical_visible_area += face.canonical_visible_area;
            page.short_edge = page.short_edge.max(face.short_edge);
        } else {
            result.push(crate::page_turn_animation::PageVisibility {
                occurrence: actual,
                ..face.clone()
            });
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shuffled_single_page_paint_binding_allows_turn_and_next_final_prepare() {
        use crate::ui_fullscreen::page_turn_submission_tests::{frame, ready_app};
        for mode in [SpreadMode::LtrCover, SpreadMode::SplitLtr] {
            let ctx = egui::Context::default();
            install(&ctx);
            let mut app = ready_app(&ctx, mode);
            app.settings.slideshow_order = crate::settings::SlideshowOrder::Random;
            app.settings.page_turn_animation_enabled = true;
            app.settings.page_turn_animation_style = PageTurnAnimationStyle::Curl;
            app.settings.page_turn_animation_duration_ms = 200;
            app.settings.slideshow_interval_secs = 3.0;
            app.begin_slideshow_playback(0);
            let next = app.viewer_sequence_order()[1];
            let mut outgoing = None;
            frame(&ctx, |ui, ctx| {
                outgoing = Some(draw_single_with_current_fit(&mut app, ui, ctx));
                app.prepare_final_demand_topologies();
            });
            assert!(outgoing.unwrap().was_accepted());
            assert!(app.page_turn_unit_binding(0).unwrap().matches_current(&app));
            assert!(app.page_turn_current_unit_presented());
            assert!(!app.page_turn_presentation.owns_cancelled_page_target(0));
            let prepared = app
                .next_final_prepare_occurrences(0)
                .expect("next single unit");
            assert_eq!(prepared, vec![SpreadPageOccurrence::navigation(next, next)]);
            let mut incoming = None;
            frame(&ctx, |ui, ctx| {
                app.advance_slideshow(ctx, 0);
                assert_eq!(app.fullscreen_idx, Some(next));
                let receipt = draw_single_with_current_fit(&mut app, ui, ctx);
                assert!(receipt.curl, "mode={mode:?}");
                incoming = Some(receipt);
            });
            assert!(incoming.unwrap().was_accepted());
            assert!(matches!(
                app.page_turn_presentation.state,
                PresentationState::Turning { .. }
            ));
            assert!(app.page_turn_presentation.owns_cancelled_page_target(next));
            assert!(!app.page_turn_presentation.owns_cancelled_page_target(0));
            assert_eq!(app.spread_mode, mode);
        }
    }

    #[test]
    fn depth_native_only_material_rehydrates_through_the_ordinary_original_worker() {
        use crate::depth_parallax::{DepthSourceMaterial, DepthSourceWait};
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("depth-native-original.png");
        image::RgbaImage::from_pixel(4, 6, image::Rgba([60, 120, 180, 255]))
            .save(&path)
            .unwrap();
        app.items = vec![GridItem::Image(path)];
        app.fullscreen_idx = Some(0);
        app.visible_indices = vec![0];
        app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
        app.spread_mode = SpreadMode::Single;
        app.reading_flow = crate::settings::ReadingFlow::Paged;
        app.settings.page_turn_animation_enabled = true;
        let source_id = crate::app::source_texture_test_support::seed(&mut app, &ctx, 0);
        let original = app.ensure_final_composite_material(&ctx, 0).unwrap();
        let native = crate::gpu_lanczos::test_native_resource(original, [2, 3]);
        let held = crate::gpu_lanczos::FullscreenPaintPayload::PresentationMaterial(
            native.capture_presentation(&ctx),
        );
        drop(native);
        assert!(held.source_texture().is_none());
        let outgoing = unit(
            &ctx,
            ctx.load_texture(
                "depth-outgoing",
                egui::ColorImage::filled([1, 1], egui::Color32::BLACK),
                Default::default(),
            ),
            99,
        );
        let fact = ViewerOperationFact {
            destination: app.page_turn_destination(),
            ..fact(99)
        };
        app.page_turn_presentation.state = PresentationState::Offered {
            outgoing,
            offer: AcceptedOffer {
                style: PageTurnAnimationStyle::Curl,
                fact,
                ready_sources: Arc::new(AcceptedSources(
                    vec![AcceptedSource {
                        occurrence: SpreadPageOccurrence::navigation(0, 0),
                        resource: held,
                        source_mipmapped: false,
                        quality: "native_output",
                    }],
                    app.page_turn_unit_binding(0).unwrap(),
                )),
                resident_bytes: 24,
                pin_bytes: 24,
                accepted_at: presentation_now(),
                duration: Duration::from_millis(200),
                forward: true,
                submission: Arc::new(SubmissionTracker::new(fact, PageTurnAnimationStyle::Curl)),
            },
        };
        app.fs_cache.clear();
        app.edit_result_cache.clear();
        app.final_composite_cache.clear();
        assert!(
            ctx.tex_manager().read().meta(source_id).is_none(),
            "the fixture must retain only the Native output, not its managed original"
        );
        let (payload, material) = app.resolve_fs_processed_payload_and_depth(&ctx, 0, false);
        assert!(payload.unwrap().source_texture().is_none());
        assert!(matches!(
            material,
            DepthSourceMaterial::NotYet(DepthSourceWait::NativeOnly)
        ));
        let pending = app
            .fs_pending
            .get(&0)
            .expect("ordinary final preparation requested original");
        assert!(matches!(
            pending.purpose,
            crate::app::FsLoadPurpose::Original {
                entry: crate::app::OriginalMaterialEntry::MaterialOnly,
            }
        ));

        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            app.poll_prefetch(&ctx, crate::app::PollPrefetchOrigin::TopLevel);
            let (payload, material) = app.resolve_fs_processed_payload_and_depth(&ctx, 0, false);
            if let DepthSourceMaterial::Ready { texture } = material {
                assert_ne!(texture.id(), source_id);
                assert_eq!(texture.resolution(), [4, 6]);
                assert_eq!(payload.unwrap().source_texture_id(), texture.id());
                assert!(app.current_final_composite_is_complete(0));
                break;
            }
            assert!(
                Instant::now() < deadline,
                "ordinary original preparation did not reach Ready"
            );
            std::thread::yield_now();
        }
    }

    pub(super) fn destination(serial: u64) -> PresentationDestination {
        PresentationDestination {
            context: crate::app::ViewerContextId::for_test(serial),
            window: None,
            viewport: egui::ViewportId::ROOT,
        }
    }
    pub(super) fn fact(batch: u64) -> ViewerOperationFact {
        ViewerOperationFact {
            destination: destination(1),
            operation_id: ViewerOperationId::Pad { batch, ordinal: 0 },
            source: egui::ViewportId::ROOT,
            phase: OperationPhase::Press,
            cause: "test",
            diagnostic_input_seq: 1,
        }
    }
    pub(super) fn receipt(ctx: &egui::Context, idx: usize) -> SubmittedUnitReceipt {
        SubmittedUnitReceipt {
            binding: SubmittedContentBinding::Ordinary,
            destination: destination(1),
            frame: ctx.cumulative_frame_nr(),
            pass: ctx.cumulative_pass_nr(),
            pages: ReceiptPages::Single((
                SpreadPageOccurrence::navigation(idx, idx),
                egui::TextureId::Managed(idx as u64),
                egui::TextureId::User(idx as u64),
                100.0,
            )),
            accepted: AcceptanceEvidence::Deferred(Arc::new(AtomicBool::new(false))),
            curl: false,
        }
    }
    pub(super) fn event(tracker: &Arc<SubmissionTracker>, kind: SubmissionKind) -> SubmissionEvent {
        SubmissionEvent {
            tracker: tracker.clone(),
            fact: fact(1),
            kind,
            accepted_at: presentation_now(),
            projected_at: presentation_now(),
            progress: 0.0,
            retained_bytes: 0,
            mesh_ms: 0.0,
            silhouette_visibility_ms: 0.0,
            tessellation_ms: 0.0,
            outer_mask_ms: 0.0,
            visible_pages: 1,
            proof: None,
        }
    }
    fn unit(ctx: &egui::Context, texture: egui::TextureHandle, serial: u64) -> Arc<PaintedUnit> {
        use crate::displayed_image_transform::*;
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(32.0, 32.0));
        let transform = DisplayedImageTransform::from_resolved_rect(
            DisplayedImageTransformInput {
                mirror_x: false,
                page_idx: 0,
                viewport_rect: rect,
                source_size: rect.size(),
                texture_size: rect.size(),
                rotation: crate::rotation_db::Rotation::None,
                free_rotation_rad: 0.0,
                content_bbox: None,
                fit_mode: FullscreenFitInput::legacy(FullscreenFitMode::Page),
                fit_scale_limits: FullscreenFitScaleLimits::default(),
                pixels_per_point: 1.0,
                placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
                pixel_fit: RectPixelFit::Texels,
            },
            rect,
        )
        .unwrap();
        Arc::new(PaintedUnit {
            binding: PageTurnUnitBinding::for_test(destination(serial)),
            pages: vec![PreparedPagedPage {
                crop: None,
                occurrence: SpreadPageOccurrence::navigation(0, 0),
                transform,
                resource: FullscreenPaintResource::resampleable(
                    0,
                    texture,
                    crate::gpu_lanczos::FullscreenPaintSourceGeneration { items: 1, input: 0 },
                )
                .into(),
                painter: ctx.debug_painter().with_clip_rect(rect),
                underlay: FsBgStyle::Solid(egui::Color32::BLACK),
                live: true,
                spine: None,
            }],
            white: None,
            reserved_bytes: Arc::new(AtomicU64::new(0)),
            evidence: AcceptanceEvidence::Immediate,
        })
    }

    #[test]
    fn source_coverage_canonical_keeps_page_underlay_and_animation_in_all_rotations() {
        use crate::displayed_image_transform::*;
        use crate::page_turn_animation::*;
        use crate::rotation_db::Rotation;
        let ctx = egui::Context::default();
        let texture = ctx.load_texture(
            "coverage-turn",
            egui::ColorImage::filled([16, 24], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let coverage = crate::source_coverage::SourceCoverage::Known(
            crate::source_coverage::EditPreviewGeometry::new(
                crate::page_dims::CanonicalPageDimensions::new(32, 32),
                (32, 32),
                (8, 4, 16, 24),
            )
            .unwrap(),
        );
        for rotation in [
            Rotation::None,
            Rotation::Cw90,
            Rotation::Cw180,
            Rotation::Cw270,
        ] {
            for empty in [false, true] {
                let mut painted = unit(&ctx, texture.clone(), 1);
                let page = &mut Arc::get_mut(&mut painted).unwrap().pages[0];
                let resource = FullscreenPaintResource::resampleable(
                    0,
                    texture.clone(),
                    crate::gpu_lanczos::FullscreenPaintSourceGeneration { items: 1, input: 0 },
                )
                .with_source_coverage(coverage);
                page.resource = resource.into();
                let frame = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 320.0));
                page.painter = ctx.debug_painter().with_clip_rect(frame);
                page.transform = DisplayedImageTransform::from_resolved_rect(
                    DisplayedImageTransformInput {
                        mirror_x: false,
                        page_idx: 0,
                        viewport_rect: frame,
                        source_size: egui::vec2(32.0, 32.0),
                        texture_size: page.resource.full_source_size_vec2(),
                        rotation,
                        free_rotation_rad: 0.0,
                        content_bbox: empty.then(|| {
                            egui::Rect::from_min_max(egui::pos2(0.8, 0.0), egui::pos2(1.0, 1.0))
                        }),
                        fit_mode: FullscreenFitInput::legacy(FullscreenFitMode::Page),
                        fit_scale_limits: FullscreenFitScaleLimits::default(),
                        pixels_per_point: 1.375,
                        placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
                        pixel_fit: RectPixelFit::Proportional,
                    },
                    frame,
                )
                .unwrap();
                let expected_frame = page.transform.paint_rect;
                let canonical = canonical_unit(&painted).unwrap();
                assert_eq!(canonical.pages[0].rect, expected_frame);
                assert!(canonical.pages[0].underlay.is_some());
                assert!(canonical.pages[0].occurrence.is_some());
                if empty {
                    assert!(
                        matches!(canonical.pages[0].material, PageMaterial::Blank { color } if color == egui::Color32::TRANSPARENT)
                    );
                } else {
                    let PageMaterial::PartialTexture { domain, uv, .. } =
                        &canonical.pages[0].material
                    else {
                        panic!("partial material expected");
                    };
                    assert!(domain.width() < 1.0 && domain.height() < 1.0);
                    assert!(uv.iter().all(|p| {
                        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0))
                            .contains(*p)
                    }));
                }
                let receipt = flat_receipt(destination(1), &ctx, &painted.pages, true);
                assert_eq!(receipt.pages().len(), 1);
                for forward in [false, true] {
                    let direction = TurnDirection {
                        reading_rtl: false,
                        forward,
                    };
                    let recipe = prepare_turn(&canonical, &canonical, direction).unwrap();
                    let final_projection =
                        project_prepared(&canonical, &canonical, direction, recipe, 1.0, false)
                            .unwrap();
                    assert!(
                        final_projection.finished,
                        "empty material still completes navigation"
                    );
                    assert!(!final_projection.visibility.incoming.is_empty());
                }
            }
        }
    }

    #[test]
    fn source_coverage_does_not_relax_incomplete_native_roi_rejection() {
        let ctx = egui::Context::default();
        let texture = ctx.load_texture(
            "coverage-incomplete-native",
            egui::ColorImage::filled([16, 24], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let mut painted = unit(&ctx, texture.clone(), 1);
        let coverage = crate::source_coverage::SourceCoverage::Known(
            crate::source_coverage::EditPreviewGeometry::new(
                crate::page_dims::CanonicalPageDimensions::new(32, 32),
                (32, 32),
                (8, 4, 16, 24),
            )
            .unwrap(),
        );
        let resource = FullscreenPaintResource::resampleable(
            0,
            texture,
            crate::gpu_lanczos::FullscreenPaintSourceGeneration { items: 1, input: 0 },
        )
        .with_source_coverage(coverage);
        Arc::get_mut(&mut painted).unwrap().pages[0].resource =
            crate::gpu_lanczos::test_native_resource_with_region(
                resource,
                [16, 24],
                egui::Rect::from_min_max(egui::pos2(0.1, 0.1), egui::pos2(0.9, 0.9)),
            )
            .into();
        assert_eq!(canonical_unit(&painted).unwrap_err(), "partial_roi");
    }

    #[test]
    fn page_turn_white_canonical_uses_normal_trim_scissor_without_a_resource_or_receipt() {
        use crate::displayed_image_transform::*;
        let ctx = egui::Context::default();
        let texture = ctx.load_texture(
            "white-trim-resource",
            egui::ColorImage::filled([32, 32], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let mut painted = unit(&ctx, texture, 1);
        let bytes = painted.retained_bytes();
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(80.0, 32.0));
        let trim_clip = egui::Rect::from_min_max(egui::pos2(0.0, 2.0), egui::pos2(80.0, 30.0));
        let white_rect = egui::Rect::from_min_size(egui::pos2(40.0, 0.0), egui::vec2(32.0, 32.0));
        let actual = Arc::get_mut(&mut painted).unwrap();
        actual.binding.mode = SpreadMode::Ltr;
        let real_rect = actual.pages[0].transform.paint_rect;
        actual.pages[0].transform = DisplayedImageTransform::from_resolved_rect(
            DisplayedImageTransformInput {
                mirror_x: false,
                page_idx: 0,
                viewport_rect: viewport,
                source_size: real_rect.size(),
                texture_size: real_rect.size(),
                rotation: crate::rotation_db::Rotation::None,
                free_rotation_rad: 0.0,
                content_bbox: None,
                fit_mode: FullscreenFitInput::legacy(FullscreenFitMode::Page),
                fit_scale_limits: FullscreenFitScaleLimits::default(),
                pixels_per_point: 1.0,
                placement: ResolvedDisplayPlacement::SingletonSpread {
                    side: SingletonSpreadPlacement::LeftWhite,
                    gap: 8.0,
                    zoom_pan: None,
                },
                pixel_fit: RectPixelFit::Texels,
            },
            real_rect,
        )
        .unwrap();
        actual.pages[0].painter = ctx.debug_painter().with_clip_rect(trim_clip);
        actual.pages[0].spine = Some((36.0, 8.0));
        actual.white = Some((white_rect, viewport.expand(10.0)));
        let canonical = canonical_unit(&painted).unwrap();
        assert_eq!(painted.retained_bytes(), bytes, "white holds no resource");
        assert_eq!(canonical.pages.len(), 2);
        assert_eq!(canonical.pages[0].rect, real_rect);
        assert_eq!(canonical.spine_x, Some(36.0));
        assert!(
            canonical
                .pages
                .iter()
                .all(|page| page.clip_rect == trim_clip)
        );
        assert_eq!(canonical.pages[1].rect, white_rect);
        assert!(canonical.pages[1].occurrence.is_none());
        let proof = flat_receipt(destination(1), &ctx, &painted.pages, false);
        assert_eq!(proof.pages().len(), 1, "white has no presentation receipt");
        for forward in [false, true] {
            let direction = crate::page_turn_animation::TurnDirection {
                reading_rtl: false,
                forward,
            };
            let recipe =
                crate::page_turn_animation::prepare_turn(&canonical, &canonical, direction)
                    .unwrap();
            let projected = crate::page_turn_animation::project_prepared(
                &canonical, &canonical, direction, recipe, 0.5, false,
            )
            .unwrap();
            assert_eq!(projected.visibility.incoming.len(), 1);
            assert!(
                projected
                    .meshes
                    .iter()
                    .all(|draw| draw.clip_rect == trim_clip)
            );
        }
    }

    #[test]
    fn page_turn_destination_clip_is_the_canvas_not_the_optional_trim_scissor() {
        let ctx = egui::Context::default();
        let texture = ctx.load_texture(
            "clip-policy",
            egui::ColorImage::filled([32, 32], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let mut outgoing = unit(&ctx, texture.clone(), 1);
        let mut incoming = unit(&ctx, texture, 1);
        let viewport = outgoing.pages[0].transform.viewport_rect;
        Arc::get_mut(&mut outgoing).unwrap().pages[0].painter =
            ctx.debug_painter().with_clip_rect(viewport.expand(20.0));
        Arc::get_mut(&mut incoming).unwrap().pages[0].painter =
            ctx.debug_painter().with_clip_rect(viewport);
        let old = canonical_unit(&outgoing).unwrap();
        let new = canonical_unit(&incoming).unwrap();
        assert_eq!(old.pages[0].clip_rect, viewport);
        assert_eq!(old.pages[0].clip_rect, new.pages[0].clip_rect);
        let direction = crate::page_turn_animation::TurnDirection {
            reading_rtl: false,
            forward: true,
        };
        assert!(crate::page_turn_animation::prepare_turn(&old, &new, direction).is_ok());
        // An actually narrower destination is still not the same canvas.
        Arc::get_mut(&mut incoming).unwrap().pages[0].painter = ctx.debug_painter().with_clip_rect(
            egui::Rect::from_min_max(viewport.min, viewport.max - egui::vec2(1.0, 0.0)),
        );
        let different = canonical_unit(&incoming).unwrap();
        assert_eq!(
            crate::page_turn_animation::prepare_turn(&old, &different, direction)
                .unwrap_err()
                .sub_check(),
            "destination_clip_changed"
        );
    }

    #[cfg(windows)]
    #[test]
    fn page_turn_settings_retire_receipts_and_ready_in_mounted_and_parked_owners() {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        let texture = ctx.load_texture(
            "settings-owner",
            egui::ColorImage::filled([4, 4], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let expected_bytes = crate::vram_budget::texture_size_texels([4, 4], true) as u64 * 4;
        let seed = |owner: &mut App, batch: u64| {
            let destination = owner.page_turn_destination();
            let accepted = Arc::new(AtomicBool::new(true));
            let incoming = Arc::new(PaintedUnit {
                binding: PageTurnUnitBinding::for_test(destination),
                evidence: AcceptanceEvidence::Deferred(accepted.clone()),
                reserved_bytes: Arc::new(AtomicU64::new(expected_bytes)),
                ..(*unit(&ctx, texture.clone(), batch)).clone()
            });
            owner.page_turn_leases.register(&incoming);
            let fact = ViewerOperationFact {
                destination,
                source: destination.viewport,
                ..fact(batch)
            };
            owner.fullscreen_idx = Some(0);
            owner.page_turn_presentation.state = PresentationState::Completing {
                incoming: incoming.clone(),
                completion: FlatCompletion::NeedFlat,
                continuation: None,
                diagnostics: CompletionDiagnostics {
                    style: PageTurnAnimationStyle::Curl,
                    fact,
                    tracker: Arc::new(SubmissionTracker::new(fact, PageTurnAnimationStyle::Curl)),
                    accepted_at: presentation_now(),
                },
            };
            owner.page_turn_external_operation(
                &ctx,
                fact.operation_id,
                OperationPhase::Press,
                "test",
            );
            assert!(owner.page_turn_defer_navigation(
                &ctx,
                1,
                None,
                crate::fs_page_load_scheduler::FsPageLoadContract::Sequential,
                Some(fact.operation_id),
            ));
            let mut receipt = flat_receipt(destination, &ctx, &incoming.pages, true);
            receipt.accepted = incoming.evidence.clone();
            if let PresentationState::Completing { completion, .. } =
                &mut owner.page_turn_presentation.state
            {
                *completion = FlatCompletion::Submitted(receipt.clone());
            }
            owner.pending_fs_page_turn_ready = Some(PendingFsPageTurnReady {
                items_generation: owner.items_generation,
                binding: owner.page_turn_unit_binding(0).unwrap().for_pending(&ctx),
                mode: owner.viewer_unit_mode(),
                slice: owner.fullscreen_page_slice,
                composition: SpreadDisplayComposition::from_navigation_pages(0, &[0]).unwrap(),
                layout: owner.fullscreen_page_layout.clone(),
                decision: FsPageTurnDecision::normal(),
                source_policy: FsSubmittedSourcePolicy::Normal,
                sources: FsNavigatorTextureSources {
                    pdf_demand_rects: Vec::new(),
                    pages: Vec::new(),
                    submission: FsDisplayUnitSubmission::Paged(receipt),
                },
            });
            accepted
        };
        let main_acceptance = seed(&mut app, 871);
        let mut parked_acceptance = None;
        let sibling = app.build_window_context_for_test(91345, |owner| {
            parked_acceptance = Some(seed(owner, 872));
        });
        assert_eq!(app.page_turn_leases.reserved_bytes(), expected_bytes);
        app.cancel_all_page_turn_effects_for_settings();
        assert_eq!(app.page_turn_leases.reserved_bytes(), expected_bytes);
        let mut accountant = crate::vram_budget::VramAccountant::default();
        app.page_turn_leases.account(&mut accountant);
        assert_eq!(accountant.finish().total_bytes(), expected_bytes);
        let check = |owner: &App, batch: u64, old: &AtomicBool| {
            assert!(owner.pending_fs_page_turn_ready.is_none());
            let PresentationState::Completing {
                incoming,
                completion: FlatCompletion::NeedFlat,
                ..
            } = &owner.page_turn_presentation.state
            else {
                panic!("settings must require a new canonical flat");
            };
            // A late old hook cannot adopt the new geometry's evidence.
            old.store(true, Ordering::Relaxed);
            assert!(!incoming.evidence.was_accepted());
            assert_eq!(
                owner
                    .page_turn_presentation
                    .continuation_operation_for_test(),
                Some((ViewerOperationId::Pad { batch, ordinal: 0 }, 1))
            );
        };
        check(&app, 871, &main_acceptance);
        assert_eq!(app.page_turn_leases.reserved_bytes(), expected_bytes);
        app.with_window_context_for_test(sibling, |owner| {
            check(owner, 872, parked_acceptance.as_ref().unwrap());
        });
        check(&app, 871, &main_acceptance);
    }

    #[test]
    fn immutable_operation_replay_ignores_diagnostic_sequence_and_claims_once() {
        let mut presentation = PageTurnPresentation::default();
        presentation.observe_for_frame((egui::ViewportId::ROOT, 1), vec![fact(1)]);
        assert!(presentation.take_candidate().is_some());
        let mut replay = fact(1);
        replay.diagnostic_input_seq = 999;
        replay.cause = "replay_metadata";
        presentation.observe_for_frame((egui::ViewportId::ROOT, 1), vec![replay]);
        assert!(presentation.take_candidate().is_none());
        presentation.observe_for_frame((egui::ViewportId::ROOT, 1), vec![]);
        assert!(presentation.take_candidate().is_none());
    }
    #[test]
    fn batch_merge_suppresses_multiple_edges_and_unclaimed_facts_expire() {
        let mut presentation = PageTurnPresentation::default();
        presentation.observe_for_frame((egui::ViewportId::ROOT, 1), vec![fact(1)]);
        presentation.observe_for_frame((egui::ViewportId::ROOT, 1), vec![fact(2)]);
        assert_eq!(presentation.transaction.facts.len(), 2);
        assert!(presentation.take_candidate().is_none());
        presentation.observe_for_frame((egui::ViewportId::ROOT, 2), vec![]);
        assert!(presentation.transaction.facts.is_empty());
        let mut continuous = fact(3);
        continuous.phase = OperationPhase::Continuous;
        presentation.observe_for_frame((egui::ViewportId::ROOT, 3), vec![continuous]);
        assert!(presentation.take_candidate().is_none());
        presentation.deactivate("disabled");
        assert!(presentation.transaction.facts.is_empty());
    }
    #[test]
    fn touch_end_inherits_start_identity_and_original_destination() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let ctx = egui::Context::default();
        install(&ctx);
        let mut app = crate::app::setup_app_for_test();
        app.settings.page_turn_animation_enabled = true;
        let touch = |phase| egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(9),
            phase,
            pos: egui::pos2(30.0, 40.0),
            force: None,
        };
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    events: vec![touch(egui::TouchPhase::Start)],
                    ..Default::default()
                },
                |ctx| app.page_turn_pre_draw(ctx),
            )
            .drop_without_applying_deltas();
        let start = app
            .page_turn_presentation
            .transaction
            .facts
            .iter()
            .find(|f| f.cause == "touch")
            .copied()
            .unwrap();
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    events: vec![touch(egui::TouchPhase::End)],
                    ..Default::default()
                },
                |ctx| app.page_turn_pre_draw(ctx),
            )
            .drop_without_applying_deltas();
        let end = app
            .page_turn_presentation
            .transaction
            .facts
            .iter()
            .find(|f| f.cause == "touch")
            .copied()
            .unwrap();
        assert!(same_operation(&start, &end));
        assert_eq!(start.destination, end.destination);
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    events: vec![touch(egui::TouchPhase::End)],
                    ..Default::default()
                },
                |ctx| app.page_turn_pre_draw(ctx),
            )
            .drop_without_applying_deltas();
        assert!(
            !app.page_turn_presentation
                .transaction
                .facts
                .iter()
                .any(|f| f.cause == "touch")
        );
    }

    #[test]
    fn pointer_delivery_preserves_original_binding_on_release() {
        let id = ViewerOperationId::Pointer {
            batch: 2,
            source: egui::ViewportId::ROOT,
            ordinal: 0,
        };
        let routed = PointerDelivery::Unrouted(id).route(destination(1)).unwrap();
        assert_eq!(routed.id(), Some(id));
        assert!(routed.route(destination(2)).is_none());
        assert_eq!(routed.route(destination(1)).unwrap().id(), Some(id));
    }
    #[test]
    fn output_plugin_accepts_only_last_actual_submission() {
        let ctx = egui::Context::default();
        install(&ctx);
        let tracker = Arc::new(SubmissionTracker::new(
            fact(1),
            PageTurnAnimationStyle::Curl,
        ));
        let mut receipts = Vec::new();
        let _ = ctx
            .run_pass(egui::RawInput::default(), |ctx| {
                let proof = receipt(ctx, 1);
                queue_submission(
                    ctx,
                    proof.clone(),
                    Some(event(&tracker, SubmissionKind::Curl)),
                );
                receipts.push(proof);
                if ctx.current_pass_index() == 0 {
                    ctx.request_discard("test replay");
                }
            })
            .drop_without_applying_deltas();
        assert_eq!(receipts.len(), 2);
        assert!(!receipts[0].was_accepted());
        assert!(receipts[1].was_accepted());
        assert_eq!(tracker.status(), SubmissionStatus::Started);
        let _ = ctx
            .run_pass(egui::RawInput::default(), |ctx| {
                queue_submission(
                    ctx,
                    receipt(ctx, 1),
                    Some(event(&tracker, SubmissionKind::Canonical)),
                )
            })
            .drop_without_applying_deltas();
        assert_eq!(tracker.status(), SubmissionStatus::Finished);
        let _ = ctx
            .run_pass(egui::RawInput::default(), |ctx| {
                queue_submission(
                    ctx,
                    receipt(ctx, 1),
                    Some(event(&tracker, SubmissionKind::Curl)),
                )
            })
            .drop_without_applying_deltas();
        assert_eq!(tracker.status(), SubmissionStatus::Finished);
    }

    #[test]
    fn egui037_continuation_submission_plugin_discard_texture_delivery_is_not_acceptance() {
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;

        for delivery in [false, true] {
            let ctx = egui::Context::default();
            install(&ctx);
            let tracker = Arc::new(SubmissionTracker::new(
                fact(1),
                PageTurnAnimationStyle::Curl,
            ));
            let receipts = Rc::new(RefCell::new(Vec::<SubmittedUnitReceipt>::new()));
            let deliveries = Rc::new(Cell::new(0));
            let scope = delivery.then(|| {
                let tracker = tracker.clone();
                let receipts = receipts.clone();
                let deliveries = deliveries.clone();
                ctx.enter_discard_texture_delivery(move |mut delta| {
                    assert!(!delta.is_empty());
                    assert_eq!(tracker.status(), SubmissionStatus::Offered);
                    assert!(
                        receipts
                            .borrow()
                            .iter()
                            .all(|receipt| !receipt.was_accepted())
                    );
                    deliveries.set(deliveries.get() + 1);
                    delta.clear(); // Explicit headless consumer; no renderer/present occurs.
                })
            });
            let texture = ctx.load_texture(
                "submission-delta",
                egui::ColorImage::filled([2, 2], egui::Color32::WHITE),
                Default::default(),
            );
            let output = ctx.run_ui(Default::default(), |ui| {
                let proof = receipt(ui.ctx(), 1);
                queue_submission(
                    ui.ctx(),
                    proof.clone(),
                    Some(event(&tracker, SubmissionKind::Curl)),
                );
                receipts.borrow_mut().push(proof);
                if ui.ctx().current_pass_index() == 0 {
                    ui.ctx().request_discard("submission delivery regression");
                }
            });
            assert_eq!(deliveries.get(), usize::from(delivery));
            let receipts = receipts.borrow();
            assert_eq!(receipts.len(), 2);
            assert!(!receipts[0].was_accepted());
            assert!(receipts[1].was_accepted());
            assert_eq!(tracker.status(), SubmissionStatus::Started);
            assert_eq!(
                output.textures_delta.set.contains_key(&texture.id()),
                !delivery
            );
            output.drop_without_applying_deltas();
            drop(receipts);
            drop(scope);
        }
    }
    #[test]
    fn discarded_canonical_completion_requires_same_actual_next_flat_output() {
        for matching in [true, false] {
            let ctx = egui::Context::default();
            install(&ctx);
            let tracker = Arc::new(SubmissionTracker::new(
                fact(1),
                PageTurnAnimationStyle::Curl,
            ));
            tracker.ledger.lock().unwrap().status = SubmissionStatus::Started;
            let _ = ctx
                .run_pass(egui::RawInput::default(), |ctx| {
                    if ctx.current_pass_index() == 0 {
                        queue_submission(
                            ctx,
                            receipt(ctx, 1),
                            Some(event(&tracker, SubmissionKind::Canonical)),
                        );
                        ctx.request_discard("canonical replay");
                    } else {
                        queue_submission(ctx, receipt(ctx, if matching { 1 } else { 2 }), None);
                    }
                })
                .drop_without_applying_deltas();
            assert_eq!(
                tracker.status(),
                if matching {
                    SubmissionStatus::Finished
                } else {
                    SubmissionStatus::Cancelled
                }
            );
        }
    }
    #[test]
    fn canceled_leaf_credits_unseen_pages_only_after_canonical_output_is_adopted() {
        let ctx = egui::Context::default();
        install(&ctx);
        let tracker = Arc::new(SubmissionTracker::new(
            fact(1),
            PageTurnAnimationStyle::Curl,
        ));
        tracker.ledger.lock().unwrap().status = SubmissionStatus::Started;
        tracker.end();
        let _ = ctx
            .run_pass(egui::RawInput::default(), |ctx| {
                if ctx.current_pass_index() == 0 {
                    queue_submission(
                        ctx,
                        receipt(ctx, 1),
                        Some(event(&tracker, SubmissionKind::Canonical)),
                    );
                    ctx.request_discard("cancel flat replay");
                } else {
                    let ledger = tracker.ledger.lock().unwrap();
                    assert!(!ledger.canonical_visible);
                    assert_eq!(ledger.visible_pages, 0);
                    drop(ledger);
                    queue_submission(ctx, receipt(ctx, 1), None);
                }
            })
            .drop_without_applying_deltas();
        let ledger = tracker.ledger.lock().unwrap();
        assert!(ledger.canonical_visible);
        assert_eq!(ledger.visible_pages, 1);
        assert_eq!(ledger.status, SubmissionStatus::Cancelled);
    }

    #[test]
    fn canceled_spread_visibility_uses_adopted_canonical_page_areas() {
        for (areas, eligible, expected_mask, fully_visible) in [
            ([100.0, 0.0], 0b11u8, 0b01u8, false),
            ([0.0, 100.0], 0b11, 0b10, false),
            ([0.0, 0.0], 0b11, 0b00, false),
            ([100.0, 100.0], 0b11, 0b11, true),
            ([100.0, 100.0], 0b01, 0b01, false),
        ] {
            // The discarded event's geometry is deliberately different. Only
            // the adopted output may supply per-page visibility evidence.
            let ctx = egui::Context::default();
            install(&ctx);
            let tracker = Arc::new(SubmissionTracker::new(
                fact(1),
                PageTurnAnimationStyle::Curl,
            ));
            tracker.ledger.lock().unwrap().status = SubmissionStatus::Started;
            tracker.end();
            take_test_events();
            let mut output = ctx.run_pass(egui::RawInput::default(), |ctx| {
                let mut proof = receipt(ctx, 1);
                let page = proof.pages()[0];
                proof.pages = ReceiptPages::Spread([
                    (page.0, page.1, page.2, 100.0),
                    (
                        SpreadPageOccurrence::navigation(2, 1),
                        egui::TextureId::Managed(2),
                        egui::TextureId::User(2),
                        100.0,
                    ),
                ]);
                if ctx.current_pass_index() == 0 {
                    let mut event = event(&tracker, SubmissionKind::Canonical);
                    event.visible_pages = eligible;
                    queue_submission(ctx, proof, Some(event));
                    ctx.request_discard("cancel spread visibility replay");
                } else {
                    let ledger = tracker.ledger.lock().unwrap();
                    assert!(!ledger.canonical_visible);
                    assert_eq!(ledger.visible_pages, 0);
                    drop(ledger);
                    for (page, area) in proof.pages.as_mut_slice().iter_mut().zip(areas) {
                        page.3 = area;
                    }
                    queue_submission(ctx, proof, None);
                }
            });
            output.textures_delta.clear();
            let ledger = tracker.ledger.lock().unwrap();
            assert_eq!(ledger.status, SubmissionStatus::Cancelled);
            assert_eq!(ledger.visible_pages, expected_mask);
            assert_eq!(ledger.canonical_visible, fully_visible);
            let events = take_test_events();
            assert_eq!(
                events
                    .iter()
                    .filter(|(_, kind, _)| *kind == "first_visible")
                    .count(),
                expected_mask.count_ones() as usize
            );
            assert_eq!(
                events
                    .iter()
                    .filter(|(_, kind, reason)| *kind == "fully_visible"
                        && *reason == "canonical_after_cancel")
                    .count(),
                usize::from(fully_visible)
            );
            assert!(!events.iter().any(|(_, kind, _)| *kind == "finish"));
        }
    }

    #[test]
    fn canonical_finish_preserves_completion_with_offscreen_spread_page() {
        for areas in [[100.0, 0.0], [100.0, 100.0]] {
            let ctx = egui::Context::default();
            install(&ctx);
            let tracker = Arc::new(SubmissionTracker::new(
                fact(1),
                PageTurnAnimationStyle::Curl,
            ));
            tracker.ledger.lock().unwrap().status = SubmissionStatus::Started;
            take_test_events();
            let mut output = ctx.run_pass(egui::RawInput::default(), |ctx| {
                let mut proof = receipt(ctx, 1);
                let page = proof.pages()[0];
                proof.pages = ReceiptPages::Spread([
                    (page.0, page.1, page.2, areas[0]),
                    (
                        SpreadPageOccurrence::navigation(2, 1),
                        egui::TextureId::Managed(2),
                        egui::TextureId::User(2),
                        areas[1],
                    ),
                ]);
                let mut event = event(&tracker, SubmissionKind::Canonical);
                event.visible_pages = 0b11;
                queue_submission(ctx, proof, Some(event));
            });
            output.textures_delta.clear();
            let ledger = tracker.ledger.lock().unwrap();
            let expected_mask: u8 = if areas[1] > 0.0 { 0b11 } else { 0b01 };
            assert_eq!(ledger.visible_pages, expected_mask);
            assert_eq!(ledger.status, SubmissionStatus::Finished);
            assert!(ledger.canonical_visible);
            let events = take_test_events();
            for expected in ["finish", "fully_visible"] {
                assert_eq!(
                    events
                        .iter()
                        .filter(|(_, kind, reason)| *kind == expected
                            && *reason == "canonical_submitted")
                        .count(),
                    1
                );
            }
            assert_eq!(
                events
                    .iter()
                    .filter(|(_, kind, _)| *kind == "first_visible")
                    .count(),
                expected_mask.count_ones() as usize
            );
        }
    }

    #[test]
    fn weak_inventory_deduplicates_shared_sources_and_releases_after_last_real_batch() {
        let ctx = egui::Context::default();
        let texture = ctx.load_texture(
            "lease",
            egui::ColorImage::filled([4, 4], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let old = unit(&ctx, texture.clone(), 1);
        let sibling = unit(&ctx, texture, 2);
        let mut inventory = PageTurnLeaseInventory::default();
        inventory.register(&old);
        inventory.register(&old);
        inventory.register(&sibling);
        assert_eq!(inventory.units.len(), 2);
        let bytes = old.retained_bytes();
        old.reserved_bytes.store(bytes, Ordering::Relaxed);
        sibling.reserved_bytes.store(bytes, Ordering::Relaxed);
        assert_eq!(inventory.reserved_bytes(), bytes);
        assert_eq!(inventory.reservation_bytes_with(&sibling), bytes);
        let mut accountant = crate::vram_budget::VramAccountant::default();
        accountant.add_texture(
            crate::vram_budget::VramSubsystem::FsCache,
            old.pages[0].resource.source_texture().unwrap(),
            true,
        );
        inventory.account(&mut accountant);
        assert_eq!(accountant.finish().total_bytes(), bytes);
        let weak = Arc::downgrade(&old);
        let output = crate::test_ui::headless_paint_output(ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(64.0, 64.0),
                )),
                ..Default::default()
            },
            |ctx| {
                let painter = ctx.debug_painter();
                paint_flat_page_at_crop_phase_then(
                    &old.pages[0],
                    &mut FlatCropPaint::WithPage,
                    || {},
                );
                crate::gpu_lanczos::retain_owner_for_fullscreen_paint_batch(&painter, old.clone());
            },
        ));
        drop(old);
        assert!(weak.upgrade().is_some());
        let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        assert!(weak.upgrade().is_some());
        drop(primitives);
        assert!(weak.upgrade().is_none());
        assert_eq!(inventory.reserved_bytes(), bytes); // sibling reservation remains
        drop(sibling);
        assert_eq!(inventory.reserved_bytes(), 0);
    }

    #[test]
    fn discarded_flat_unit_is_unadopted_until_its_actual_receipt_is_accepted() {
        let ctx = egui::Context::default();
        install(&ctx);
        let texture = ctx.load_texture(
            "discarded-flat",
            egui::ColorImage::filled([4, 4], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let mut outgoing = unit(&ctx, texture, 1);
        let proof = receipt(&ctx, 0);
        Arc::make_mut(&mut outgoing).evidence = proof.accepted.clone();
        let _ = ctx
            .run_pass(egui::RawInput::default(), |ctx| {
                if ctx.current_pass_index() == 0 {
                    queue_submission(ctx, proof.clone(), None);
                    ctx.request_discard("never shown outgoing");
                }
            })
            .drop_without_applying_deltas();
        assert!(!outgoing.evidence.was_accepted());
        // The runtime Offered -> Turning guard reads this exact shared proof.
        let _ = ctx
            .run_pass(egui::RawInput::default(), |ctx| {
                queue_submission(ctx, proof.clone(), None)
            })
            .drop_without_applying_deltas();
        assert!(outgoing.evidence.was_accepted());
    }

    #[test]
    fn same_material_flat_replay_replaces_unaccepted_outgoing_proof() {
        let ctx = egui::Context::default();
        install(&ctx);
        let texture = ctx.load_texture(
            "replay-adoption",
            egui::ColorImage::filled([4, 4], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let mut previous = unit(&ctx, texture, 1);
        let discarded = receipt(&ctx, 0);
        Arc::make_mut(&mut previous).evidence = discarded.accepted.clone();
        let mut next = Arc::new((*previous).clone());
        let adopted = receipt(&ctx, 0);
        Arc::make_mut(&mut next).evidence = adopted.accepted.clone();
        assert!(previous.same_material_and_geometry(&next));
        let selected = PaintedUnit::select_flat(previous, &next);
        assert!(Arc::ptr_eq(&selected, &next));
        let _ = ctx
            .run_pass(egui::RawInput::default(), |ctx| {
                queue_submission(ctx, adopted.clone(), None)
            })
            .drop_without_applying_deltas();
        assert!(selected.evidence.was_accepted());
        assert!(!discarded.was_accepted());
        assert!(Arc::ptr_eq(
            &PaintedUnit::select_flat(selected.clone(), &next),
            &selected
        ));
    }

    #[test]
    fn same_material_flat_replay_replaces_changed_content_binding() {
        let ctx = egui::Context::default();
        let app =
            crate::ui_fullscreen::page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
        let texture = ctx.load_texture(
            "content-binding",
            egui::ColorImage::filled([4, 4], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let mut previous = unit(&ctx, texture, 1);
        Arc::make_mut(&mut previous).binding.content = vec![app.page_turn_content(0)];
        let mut current = Arc::new((*previous).clone());
        Arc::make_mut(&mut current).binding.content[0].gap += 1;
        assert!(previous.evidence.was_accepted());
        assert!(previous.same_material_and_geometry(&current));
        assert_ne!(previous.content[0].gap, current.content[0].gap);
        assert!(Arc::ptr_eq(
            &PaintedUnit::select_flat(previous, &current),
            &current
        ));
    }

    #[test]
    fn offered_cancel_releases_reservation_but_preserves_flat_and_sibling_leases() {
        let ctx = egui::Context::default();
        let texture = ctx.load_texture(
            "cancel",
            egui::ColorImage::filled([4, 4], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let outgoing = unit(&ctx, texture.clone(), 1);
        let sibling = unit(&ctx, texture, 2);
        let bytes = outgoing.retained_bytes();
        outgoing.reserved_bytes.store(bytes, Ordering::Relaxed);
        sibling.reserved_bytes.store(bytes, Ordering::Relaxed);
        let mut inventory = PageTurnLeaseInventory::default();
        inventory.register(&outgoing);
        inventory.register(&sibling);
        let mut presentation = PageTurnPresentation::default();
        presentation.state = PresentationState::Offered {
            outgoing: outgoing.clone(),
            offer: AcceptedOffer {
                style: PageTurnAnimationStyle::Curl,
                fact: fact(1),
                ready_sources: Arc::new(AcceptedSources(Vec::new(), outgoing.binding.clone())),
                resident_bytes: bytes,
                pin_bytes: bytes,
                accepted_at: presentation_now(),
                duration: Duration::from_millis(200),
                forward: true,
                submission: Arc::new(SubmissionTracker::new(
                    fact(1),
                    PageTurnAnimationStyle::Curl,
                )),
            },
        };
        presentation.cancel("new_operation");
        assert!(matches!(presentation.state, PresentationState::Flat(_)));
        assert_eq!(outgoing.reserved_bytes.load(Ordering::Relaxed), 0);
        assert_eq!(inventory.reserved_bytes(), bytes);
        drop(sibling);
        assert_eq!(inventory.reserved_bytes(), 0);
        let mut accountant = crate::vram_budget::VramAccountant::default();
        inventory.account(&mut accountant);
        assert_eq!(accountant.finish().total_bytes(), bytes);
    }

    #[test]
    fn canonical_uv_matches_normal_paint_for_rounded_trimmed_and_rotated_rects() {
        use crate::displayed_image_transform::*;
        let ctx = egui::Context::default();
        for rotation in [
            crate::rotation_db::Rotation::None,
            crate::rotation_db::Rotation::Cw90,
            crate::rotation_db::Rotation::Cw180,
            crate::rotation_db::Rotation::Cw270,
        ] {
            let rect = egui::Rect::from_min_size(
                egui::pos2(27.333334, 11.125),
                egui::vec2(266.66666, 400.0),
            );
            let transform = DisplayedImageTransform::from_resolved_rect(
                DisplayedImageTransformInput {
                    mirror_x: false,
                    page_idx: 0,
                    viewport_rect: egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600.0, 600.0),
                    ),
                    source_size: egui::vec2(80.0, 120.0),
                    texture_size: egui::vec2(80.0, 120.0),
                    rotation,
                    free_rotation_rad: 0.0,
                    content_bbox: Some(egui::Rect::from_min_max(
                        egui::pos2(0.1, 0.2),
                        egui::pos2(0.9, 0.8),
                    )),
                    fit_mode: FullscreenFitInput::legacy(FullscreenFitMode::Page),
                    fit_scale_limits: FullscreenFitScaleLimits::default(),
                    pixels_per_point: 1.0,
                    placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
                    pixel_fit: RectPixelFit::Texels,
                },
                rect,
            )
            .unwrap();
            let output = crate::test_ui::headless_paint_output(ctx.run_pass(
                egui::RawInput::default(),
                |ctx| {
                    transform.paint_texture(
                        &ctx.debug_painter(),
                        egui::TextureId::User(19),
                        egui::Color32::WHITE,
                    )
                },
            ));
            let mesh = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == egui::TextureId::User(19) => {
                        Some(mesh)
                    }
                    _ => None,
                })
                .unwrap();
            assert_eq!(
                canonical_source_uv(&transform),
                mesh.vertices
                    .iter()
                    .map(|v| v.uv)
                    .collect::<Vec<_>>()
                    .as_slice()
            );
            assert!(canonical_source_uv(&transform).iter().all(|uv| {
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)).contains(*uv)
            }));

            output.drop_without_applying_deltas();
        }
    }
    #[test]
    fn raw_cache_is_displayable_and_offer_never_starts_processing() {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.items = vec![GridItem::Image(std::path::PathBuf::from(
            "c:/page-turn/cold.png",
        ))];
        app.items_generation = 41;
        app.fullscreen_idx = Some(0);
        app.reading_flow = crate::settings::ReadingFlow::Paged;
        app.settings.page_turn_animation_enabled = true;
        let image = egui::ColorImage::filled([4, 4], egui::Color32::WHITE);
        let tex = ctx.load_texture("cold", image.clone(), egui::TextureOptions::LINEAR);
        app.fs_cache.insert(
            0,
            FsCacheEntry::Static {
                preview: None,
                pdf_rerender_failures: Vec::new(),
                pdf_metadata: None,
                tex,
                pixels: Arc::new(image),
                source_dims: Some([4, 4]),
                load_seq: 1,
                animation: crate::fs_animation::StaticAnimationState::Still,
            },
        );
        assert!(app.resolve_fs_display_tex(0, false).is_some());
        assert!(app.page_turn_normal_ready_texture(0).is_some());
        let _ = ctx
            .run_pass(egui::RawInput::default(), |ctx| {
                app.page_turn_external_operation(
                    ctx,
                    ViewerOperationId::Pad {
                        batch: 73,
                        ordinal: 0,
                    },
                    OperationPhase::Press,
                    "test",
                );
                app.offer_page_turn(ctx, 0, true);
            })
            .drop_without_applying_deltas();
        assert!(matches!(
            app.page_turn_presentation.state,
            PresentationState::Inactive
        ));
        assert!(app.final_composite_cache.is_empty());
        assert!(app.edit_result_cache.is_empty());
        assert!(app.comic_docs.is_empty());
    }

    #[test]
    fn resident_source_keeps_selected_producer_basis_when_thumbnail_and_final_share_an_allocation()
    {
        use crate::material_display_basis::MaterialDisplayBasis;
        use crate::source_coverage::SourceCoverage;
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.items = vec![GridItem::Image(std::path::PathBuf::from(
            "C:/material/alias.png",
        ))];
        let pixels = Arc::new(egui::ColorImage::filled([8, 12], egui::Color32::WHITE));
        let texture = ctx.load_texture(
            "resident-shared",
            (*pixels).clone(),
            egui::TextureOptions::LINEAR,
        );
        app.thumbnails = vec![ThumbnailState::loaded_raster(
            texture.clone(),
            crate::thumb_loader::ThumbLoadOrigin::UpgradeableCache,
            false,
            12,
            SourceCoverage::FullSource,
            Some((6000, 9000)),
            None,
        )];
        let thumbnail_basis = app
            .fs_thumbnail_resource_for_display(0)
            .unwrap()
            .display_basis();
        let (thumbnail, quality) = app.page_turn_resident_source(0).unwrap();
        assert_eq!(quality, "thumbnail");
        assert_eq!(thumbnail.display_basis(), thumbnail_basis);

        let final_basis =
            MaterialDisplayBasis::from_sampler(texture.resolution(), SourceCoverage::FullSource);
        assert_ne!(
            final_basis, thumbnail_basis,
            "logical producers retain their own accepted fit facts"
        );
        let key = app.final_composite_key_for_pixels(
            app.current_edit_result_key(0),
            pixels.resolution(),
            app.effective_params(0),
        );
        app.final_composite_cache.insert(
            key,
            crate::app::FinalCompositeEntry {
                sequence: 0,
                colorize_input_only: false,
                ai_colorize_conditions: None,
                colorize_applicability: None,
                colorize_stats: None,
                ai_colorize: Default::default(),
                ai_colorize_fade: None,
                has_transparency: false,
                display_basis: final_basis,
                canonical_dims: None,
                source_size: pixels.resolution(),
                pixels,
                texture: texture.clone(),
                texture_options: egui::TextureOptions::LINEAR,
                complete: true,
                ai_applied: None,
            },
        );
        let (selected, quality) = app.page_turn_resident_source(0).unwrap();
        assert_eq!(quality, "final");
        assert_eq!(selected.source_texture_id(), thumbnail.source_texture_id());
        assert_eq!(selected.display_basis(), final_basis);
        app.final_composite_cache.clear();
        app.thumbnails[0] = ThumbnailState::Evicted;
        let payload = app.fullscreen_paint_payload_for_resource(0, selected);
        assert_eq!(
            payload.display_basis(),
            final_basis,
            "accepted source remains a material through offer payload conversion"
        );
        assert_eq!(thumbnail.display_basis(), thumbnail_basis);
    }

    fn draw_single_with_current_fit(
        app: &mut App,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
    ) -> SubmittedUnitReceipt {
        let idx = app.fullscreen_idx.unwrap();
        let decision = app.fs_page_turn_decision_for_frame(ctx, idx);
        let composition = app.spread_display_composition_for_anchor(idx);
        let pages = composition.pages_in_screen_order(app.viewer_unit_mode());
        assert_eq!(pages.len(), 1);
        let selected = app.resolve_fs_processed_material(ctx, idx, false);
        let payload = app.fullscreen_paint_payload_for_page(idx, selected, false);
        let thumbnail = app.fs_thumbnail_resource_for_display(idx).ok();
        let mut sources = FsNavigatorTextureSources::default();
        app.fullscreen_page_layout
            .begin(FullscreenPageLayoutKind::Single);
        let transform = app
            .draw_fs_image_with_receipt(
                ui,
                ui.max_rect(),
                idx,
                app.fs_page_coordinate_source_size(idx),
                FsPageLayoutSource::CurrentItem,
                None,
                None,
                composition.singleton_placement(),
                payload.as_ref(),
                thumbnail.as_ref(),
                false,
                false,
                false,
                crate::rotation_db::Rotation::None,
                None,
                0.0,
                &FsBgStyle::Solid(egui::Color32::WHITE),
                "",
                false,
                app.effective_fullscreen_fit_mode(),
                app.fullscreen_fit_scale_limits(ctx.pixels_per_point()),
                None,
                Some(&mut sources),
                true,
                None,
                crate::ui_fullscreen::page_turn::FlatCropPaint::WithPage,
            )
            .expect("accepted fit metadata permits ordinary drawing");
        app.fullscreen_page_layout
            .push_occurrence(transform, pages[0]);
        assert!(sources.rebind_occurrences(&pages, || {
            pages
                .first()
                .and_then(|o| app.page_turn_unit_binding(o.navigation_anchor_idx))
        }));
        let FsDisplayUnitSubmission::Paged(receipt) = &sources.submission else {
            panic!("ordinary draw must submit its page-turn receipt");
        };
        let receipt = receipt.clone();
        app.emit_fs_page_turn_ready_for_display_unit(ctx, &composition, decision, &sources);
        receipt
    }

    fn specified_thumbnail_admission_app(
        ctx: &egui::Context,
        pdf: bool,
    ) -> crate::app::AppTestEnvForTest {
        use crate::ui_fullscreen::page_turn_submission_tests::ready_app;
        install(ctx);
        let mut app = ready_app(ctx, SpreadMode::Single);
        // ready_app seeds samplers with its synthetic items generation. Exercise
        // the worker receipt protocol under an actual synchronized generation.
        let resident_sources: Vec<_> = (0..app.items.len())
            .map(|idx| (idx, app.fs_cache.remove(&idx).unwrap()))
            .collect();
        app.bump_items_generation();
        for (idx, entry) in resident_sources {
            app.fs_cache.insert(idx, entry);
            app.record_page_dims_for_spread(idx, (80, 120));
        }
        app.settings.page_turn_animation_enabled = true;
        app.settings.page_turn_animation_duration_ms = 200;
        app.settings.fullscreen_fit_mode = FullscreenFitMode::SpecifiedScale;
        app.settings.fullscreen_specified_scale = crate::settings::FullscreenSpecifiedScale {
            width: crate::settings::SpecifiedScaleAxisSetting::disabled(
                crate::settings::SpecifiedScaleAxis::PercentTenths(1000),
            ),
            height: crate::settings::SpecifiedScaleAxisSetting::enabled(
                crate::settings::SpecifiedScaleAxis::LogicalPixels(100),
            ),
        };
        app.thumbnails = vec![ThumbnailState::Pending; app.items.len()];
        let item_count = app.items.len();
        app.image_metas.resize(item_count, None);
        app.details_order = app.visible_indices.clone();
        app.fs_cache.remove(&1).unwrap();
        if pdf {
            app.items[1] = GridItem::PdfPage {
                pdf_path: app.tmp.path().join("missing-fit-metadata.pdf"),
                page_num: 0,
                content_type: None,
            };
        }
        app.keep_range = (0, app.items.len());
        app.keep_set.insert(1);
        app.requested.insert(1, false);
        // Exercise real thumbnail acceptance: a legacy catalog row lacks source
        // dimensions; the initial PDF thumbnail has a page box but no content type.
        let initial = crate::thumb_loader::ThumbMsg::from_legacy_parts(
            1,
            Some(egui::ColorImage::filled([8, 12], egui::Color32::WHITE)),
            crate::thumb_loader::ThumbLoadOrigin::UpgradeableCache,
            false,
            None,
            pdf.then_some((80, 120)),
            pdf.then_some((80_000, 120_000)),
            false,
            false,
            0,
            app.items_generation,
        );
        app.poll_thumbnail_result_for_test(ctx, initial);
        app
    }

    #[test]
    fn specified_pdf_metadata_missing_skips_pin_and_adoption_restores_canonical_ready() {
        use crate::material_display_basis::MaterialBasisUnavailable;
        use crate::ui_fullscreen::page_turn_submission_tests::frame;
        let ctx = egui::Context::default();
        let mut app = specified_thumbnail_admission_app(&ctx, true);
        let initial = app.fs_thumbnail_resource_for_display(1).unwrap();
        let unavailable = MaterialBasisUnavailable::PdfMetadataUnavailable;
        assert_eq!(initial.display_basis().specified(), Err(unavailable));
        let mut outgoing = None;
        frame(&ctx, |ui, ctx| {
            outgoing = Some(draw_single_with_current_fit(&mut app, ui, ctx));
        });
        assert!(outgoing.unwrap().was_accepted());
        assert!(app.page_turn_current_unit_presented());
        take_test_events();
        let leases_before = app.page_turn_leases.sources.len();
        let reserved_before = app.page_turn_leases.reserved_bytes();
        frame(&ctx, |_, ctx| {
            let operation = ViewerOperationId::Pad {
                batch: next_operation_batch(),
                ordinal: 0,
            };
            app.page_turn_external_operation(ctx, operation, OperationPhase::Press, "test");
            app.offer_page_turn_with_operation(ctx, 1, true, Some(operation));
        });
        assert!(matches!(
            app.page_turn_presentation.state,
            PresentationState::Flat(_)
        ));
        assert!(app.page_turn_held_resource(1).is_none());
        assert_eq!(app.page_turn_leases.sources.len(), leases_before);
        assert_eq!(app.page_turn_leases.reserved_bytes(), reserved_before);
        let events = take_test_events();
        assert_eq!(
            events
                .iter()
                .filter(|(_, kind, reason)| *kind == "skip" && *reason == "fit_basis_unavailable")
                .count(),
            1
        );
        assert!(!events.iter().any(|(_, kind, _)| *kind == "offered"));

        app.fullscreen_idx = Some(1);
        // The actual fullscreen worker result republishes the thumbnail's
        // descriptor. The old immutable material must remain unchanged.
        let generation = app.items_generation;
        assert!(app.fs_upload_backlog.push_for_generation(
            generation,
            crate::app::FsUploadResult::new(
                1,
                crate::fs_animation::FsLoadResult::StaticPdf {
                    ci: egui::ColorImage::filled([8, 12], egui::Color32::WHITE),
                    source_dims: [80, 120],
                    page_size_points: crate::pdf_loader::PdfPageSizePoints {
                        width: 80.0,
                        height: 120.0,
                    },
                    content_type: crate::pdf_loader::PdfPageContentType::Vector,
                },
                1,
                crate::app::FsLoadPurpose::for_page(true),
            ),
        ));
        app.poll_prefetch(&ctx, crate::app::PollPrefetchOrigin::TopLevel);
        let adopted = app.fs_thumbnail_resource_for_display(1).unwrap();
        assert_eq!(adopted.source_texture_id(), initial.source_texture_id());
        assert!(adopted.display_basis().specified().is_ok());
        assert_eq!(initial.display_basis().specified(), Err(unavailable));
        let mut recovered = None;
        frame(&ctx, |ui, ctx| {
            recovered = Some(draw_single_with_current_fit(&mut app, ui, ctx));
        });
        let recovered = recovered.unwrap();
        assert!(recovered.was_accepted());
        assert!(!recovered.curl);
        assert!(app.page_turn_current_unit_presented());
        assert!(app.page_turn_held_resource(1).is_none());
        frame(&ctx, |_, ctx| {
            let operation = ViewerOperationId::Pad {
                batch: next_operation_batch(),
                ordinal: 0,
            };
            app.page_turn_external_operation(ctx, operation, OperationPhase::Press, "test");
            app.offer_page_turn_with_operation(ctx, 2, true, Some(operation));
            assert!(matches!(
                app.page_turn_presentation.state,
                PresentationState::Offered { .. }
            ));
            assert!(app.page_turn_held_resource(2).is_some());
        });
    }

    #[test]
    fn specified_legacy_catalog_without_source_dimensions_completes_and_accepts_next_page() {
        use crate::ui_fullscreen::page_turn_submission_tests::frame;
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let origin = Instant::now();
        let clock = super::clock_tests::TestClock::at(origin);
        let ctx = egui::Context::default();
        let mut app = specified_thumbnail_admission_app(&ctx, false);
        let initial = app.fs_thumbnail_resource_for_display(1).unwrap();
        assert!(matches!(
            app.thumbnails[1],
            ThumbnailState::Loaded {
                source_dims: None,
                ..
            }
        ));
        assert_eq!(
            initial.display_basis().specified().unwrap(),
            crate::fullscreen_specified_scale::FullscreenFitBasis::new(
                egui::vec2(8.0, 12.0),
                egui::vec2(8.0, 12.0),
            )
            .unwrap(),
            "the accepted legacy row keeps its released sampler stand-in basis",
        );
        frame(&ctx, |ui, ctx| {
            draw_single_with_current_fit(&mut app, ui, ctx);
        });
        assert!(app.page_turn_current_unit_presented());
        take_test_events();
        let operation = ViewerOperationId::Pad {
            batch: next_operation_batch(),
            ordinal: 0,
        };
        let mut first = None;
        frame(&ctx, |ui, ctx| {
            app.page_turn_external_operation(ctx, operation, OperationPhase::Press, "test");
            app.offer_page_turn_with_operation(ctx, 1, true, Some(operation));
            assert!(matches!(
                app.page_turn_presentation.state,
                PresentationState::Offered { .. }
            ));
            let held = app.page_turn_held_resource(1).unwrap();
            assert_eq!(held.source_texture_id(), initial.source_texture_id());
            assert_eq!(held.display_basis(), initial.display_basis());
            app.fullscreen_idx = Some(1);
            let receipt = draw_single_with_current_fit(&mut app, ui, ctx);
            assert!(receipt.curl);
            assert!(!receipt.was_accepted());
            first = Some(receipt);
        });
        assert!(first.unwrap().was_accepted());
        let tracker = match &app.page_turn_presentation.state {
            PresentationState::Turning { offer, .. } => offer.submission.clone(),
            _ => panic!("legacy catalog material must enter the ordinary turn"),
        };
        assert_eq!(tracker.status(), SubmissionStatus::Started);
        clock.set(tracker.started_at().unwrap() + Duration::from_secs(1));
        let mut flat = None;
        frame(&ctx, |ui, ctx| {
            app.begin_page_turn_viewer_frame(ctx, false);
            let receipt = draw_single_with_current_fit(&mut app, ui, ctx);
            assert!(!receipt.curl);
            flat = Some(receipt);
        });
        assert!(flat.unwrap().was_accepted());
        assert_eq!(tracker.status(), SubmissionStatus::Finished);
        let mut next_receipt = None;
        frame(&ctx, |ui, ctx| {
            app.begin_page_turn_viewer_frame(ctx, false);
            assert_eq!(app.fullscreen_idx, Some(1));
            assert!(app.page_turn_current_unit_presented());
            assert!(!app.page_turn_barrier_active());
            assert!(!app.fs_navigation_sequence_blocks_new_target());
            assert!(app.pending_fs_page_turn_ready.is_none());
            let next = ViewerOperationId::Pad {
                batch: next_operation_batch(),
                ordinal: 0,
            };
            app.page_turn_external_operation(ctx, next, OperationPhase::Press, "test");
            app.offer_page_turn_with_operation(ctx, 2, true, Some(next));
            assert!(matches!(
                app.page_turn_presentation.state,
                PresentationState::Offered { .. }
            ));
            assert!(app.page_turn_held_resource(2).is_some());
            app.fullscreen_idx = Some(2);
            let receipt = draw_single_with_current_fit(&mut app, ui, ctx);
            assert!(receipt.curl);
            next_receipt = Some(receipt);
        });
        assert!(next_receipt.unwrap().was_accepted());
        let next_tracker = match &app.page_turn_presentation.state {
            PresentationState::Turning { offer, .. } => offer.submission.clone(),
            _ => panic!("the next page must also submit its ordinary turn"),
        };
        clock.set(next_tracker.started_at().unwrap() + Duration::from_secs(1));
        frame(&ctx, |ui, ctx| {
            app.begin_page_turn_viewer_frame(ctx, false);
            assert!(!draw_single_with_current_fit(&mut app, ui, ctx).curl);
        });
        assert_eq!(next_tracker.status(), SubmissionStatus::Finished);
        frame(&ctx, |ui, ctx| {
            app.begin_page_turn_viewer_frame(ctx, false);
            assert_eq!(app.fullscreen_idx, Some(2));
            assert!(!draw_single_with_current_fit(&mut app, ui, ctx).curl);
            assert!(!app.page_turn_barrier_active());
            assert!(!app.fs_navigation_sequence_blocks_new_target());
        });
        assert!(app.page_turn_current_unit_presented());
        let events: Vec<_> = take_test_events()
            .into_iter()
            .filter(|(fact, _, _)| fact.operation_id == operation)
            .collect();
        for expected in ["opportunity", "offered", "start", "finish", "fully_visible"] {
            assert_eq!(
                events
                    .iter()
                    .filter(|(_, kind, _)| *kind == expected)
                    .count(),
                1,
                "{expected}: {events:?}",
            );
        }
        assert!(
            !events
                .iter()
                .any(|(_, kind, _)| matches!(*kind, "skip" | "cancel")),
            "{events:?}",
        );
    }

    #[test]
    fn source_texture_sharing_native_roi_keeps_only_output_after_all_source_owners_drop() {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.items = vec![GridItem::Image(std::path::PathBuf::from(
            "C:/shared/native.png",
        ))];
        let id = crate::app::source_texture_test_support::seed(&mut app, &ctx, 0);
        let input = app.ensure_final_composite_material(&ctx, 0).unwrap();
        assert_eq!(input.source_texture_id(), id);
        let native = crate::gpu_lanczos::test_native_resource_with_region(
            input,
            [2, 3],
            egui::Rect::from_min_max(egui::pos2(0.25, 0.25), egui::pos2(0.75, 0.75)),
        );
        let output_id = native.paint_texture_id();
        let material = native.capture_presentation(&ctx);
        drop(native);
        app.fs_cache.clear();
        app.edit_result_cache.clear();
        app.final_composite_cache.clear();
        assert!(ctx.tex_manager().read().meta(id).is_none());
        assert_eq!(material.paint_texture_id(), output_id);
        let mut accountant = crate::vram_budget::VramAccountant::default();
        material.account_material(&mut accountant);
        assert_eq!(accountant.finish().total_texels, 6);
    }
    #[test]
    fn accepted_exclusion_claims_single_repeat_once_and_does_not_attribute_multi_edges() {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.settings.page_turn_animation_enabled = true;
        let _ = ctx
            .run_pass(egui::RawInput::default(), |ctx| {
                app.page_turn_external_operation(
                    ctx,
                    ViewerOperationId::Pad {
                        batch: 91,
                        ordinal: 0,
                    },
                    OperationPhase::Repeat,
                    "test",
                );
                app.page_turn_excluded_navigation(ctx, "repeat_operation");
                assert!(
                    app.page_turn_presentation.transaction.disposition
                        == OperationDisposition::Excluded
                );
                app.page_turn_external_operation(
                    ctx,
                    ViewerOperationId::Pad {
                        batch: 91,
                        ordinal: 0,
                    },
                    OperationPhase::Repeat,
                    "replay_metadata",
                );
                app.page_turn_excluded_navigation(ctx, "repeat_operation");
                assert!(
                    app.page_turn_presentation.transaction.disposition
                        == OperationDisposition::Excluded
                );
            })
            .drop_without_applying_deltas();
        let _ = ctx
            .run_pass(egui::RawInput::default(), |ctx| {
                app.page_turn_external_operations(
                    ctx,
                    &[
                        (
                            ViewerOperationId::Pad {
                                batch: 92,
                                ordinal: 0,
                            },
                            OperationPhase::Press,
                            "test",
                        ),
                        (
                            ViewerOperationId::Pad {
                                batch: 92,
                                ordinal: 1,
                            },
                            OperationPhase::Press,
                            "test",
                        ),
                    ],
                );
                app.page_turn_excluded_navigation(ctx, "ambiguous");
                assert!(
                    app.page_turn_presentation.transaction.disposition
                        == OperationDisposition::Excluded
                );
            })
            .drop_without_applying_deltas();
    }

    #[test]
    fn accepted_new_operation_that_cancels_turn_is_excluded_once_without_readmission() {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.settings.page_turn_animation_enabled = true;
        let texture = ctx.load_texture(
            "supersession",
            egui::ColorImage::filled([4, 4], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let outgoing = unit(&ctx, texture.clone(), 1);
        let incoming = unit(&ctx, texture, 1);
        let tracker = Arc::new(SubmissionTracker::new(
            fact(1),
            PageTurnAnimationStyle::Curl,
        ));
        tracker.ledger.lock().unwrap().status = SubmissionStatus::Started;
        let _ = ctx
            .run_pass(egui::RawInput::default(), |ctx| {
                app.page_turn_external_operation(
                    ctx,
                    ViewerOperationId::Pad {
                        batch: 110,
                        ordinal: 0,
                    },
                    OperationPhase::Press,
                    "test",
                );
                let old_fact = app.page_turn_presentation.take_candidate().unwrap();
                app.page_turn_presentation.state = PresentationState::Turning {
                    projection: prepare_leaf(
                        &outgoing,
                        &incoming,
                        true,
                        PageTurnAnimationStyle::Curl,
                    )
                    .unwrap(),
                    clock: MotionClock::AwaitingAcceptedOutput,
                    outgoing: outgoing.clone(),
                    incoming: incoming.clone(),
                    offer: AcceptedOffer {
                        style: PageTurnAnimationStyle::Curl,
                        fact: old_fact,
                        ready_sources: Arc::new(AcceptedSources(
                            Vec::new(),
                            outgoing.binding.clone(),
                        )),
                        resident_bytes: 0,
                        pin_bytes: 0,
                        accepted_at: presentation_now(),
                        duration: Duration::from_millis(200),
                        forward: true,
                        submission: tracker.clone(),
                    },
                };
            })
            .drop_without_applying_deltas();
        // The active turn originated in a previous frame. Distinct operations
        // in one physical frame are intentionally an ambiguous transaction.
        let _ = ctx
            .run_pass(egui::RawInput::default(), |ctx| {
                app.page_turn_external_operation(
                    ctx,
                    ViewerOperationId::Pad {
                        batch: 111,
                        ordinal: 0,
                    },
                    OperationPhase::Repeat,
                    "test",
                );
                assert!(matches!(
                    app.page_turn_presentation.state,
                    PresentationState::Completing { .. }
                ));
                assert!(
                    app.page_turn_presentation.transaction.disposition
                        == OperationDisposition::Cancelled
                );
                assert_eq!(tracker.status(), SubmissionStatus::Cancelled);
                app.page_turn_excluded_navigation(ctx, "repeat_operation");
                assert!(
                    app.page_turn_presentation.transaction.disposition
                        == OperationDisposition::Excluded
                );
                assert!(app.page_turn_presentation.take_candidate().is_none());
                app.page_turn_external_operation(
                    ctx,
                    ViewerOperationId::Pad {
                        batch: 111,
                        ordinal: 0,
                    },
                    OperationPhase::Repeat,
                    "replay_metadata",
                );
                app.page_turn_excluded_navigation(ctx, "repeat_operation");
                assert!(
                    app.page_turn_presentation.transaction.disposition
                        == OperationDisposition::Excluded
                );
                assert!(app.page_turn_presentation.take_candidate().is_none());
            })
            .drop_without_applying_deltas();
        assert!(app.fullscreen_idx.is_none()); // Observer never navigates or queues a target.
    }

    #[test]
    fn off_receipt_has_stack_pages_and_immediate_evidence() {
        let ctx = egui::Context::default();
        let texture = ctx.load_texture(
            "off",
            egui::ColorImage::filled([4, 4], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let unit = unit(&ctx, texture, 1);
        let proof = flat_receipt(destination(1), &ctx, &unit.pages, true);
        assert!(proof.was_accepted());
        assert!(proof.accepted_ledger().is_none());
        assert!(matches!(proof.pages, ReceiptPages::Single(_)));
    }
    #[test]
    fn slideshow_policy_uses_adopted_interval() {
        let duration = Duration::from_millis(200);
        assert!(!slideshow_interval_allows_turn(
            duration,
            Duration::from_millis(199)
        ));
        assert!(slideshow_interval_allows_turn(duration, duration));
        assert!(slideshow_interval_allows_turn(
            duration,
            Duration::from_secs(3)
        ));
    }

    #[test]
    fn stage_one_shape_scope_keeps_pairs_in_cover_books_and_logs_other_shapes() {
        let navigation = |idx| SpreadPageOccurrence {
            idx,
            role: SpreadPageRole::Navigation,
            navigation_anchor_idx: 1,
        };
        let cover = SpreadPageOccurrence {
            idx: 0,
            role: SpreadPageRole::FrontCoverSupplement,
            navigation_anchor_idx: 1,
        };
        for mode in [
            SpreadMode::Ltr,
            SpreadMode::Rtl,
            SpreadMode::LtrCover,
            SpreadMode::RtlCover,
        ] {
            assert_eq!(
                stage_one_shape_reason(mode, [navigation(1), navigation(2)], false),
                None
            );
            assert_eq!(stage_one_shape_reason(mode, [navigation(1)], false), None);
            assert_eq!(
                stage_one_shape_reason(mode, [navigation(1), cover], false),
                (!mode.has_cover()).then_some("stage1_cover_or_single_companion")
            );
            for invalid in [
                vec![cover],
                vec![cover, cover],
                vec![navigation(1), navigation(2), cover],
                vec![navigation(2), cover],
                vec![navigation(1), SpreadPageOccurrence { idx: 1, ..cover }],
                vec![
                    navigation(1),
                    SpreadPageOccurrence {
                        navigation_anchor_idx: 2,
                        ..cover
                    },
                ],
            ] {
                assert_eq!(
                    stage_one_shape_reason(mode, invalid, false),
                    Some("stage1_cover_or_single_companion")
                );
            }
            assert_eq!(
                stage_one_shape_reason(mode, [navigation(1), cover], true),
                Some("stage1_cover_or_single_companion")
            );
        }
        assert_eq!(
            stage_one_shape_reason(SpreadMode::Single, [navigation(1)], false),
            None
        );
        assert_eq!(
            stage_one_shape_reason(SpreadMode::SplitRtl, [navigation(1)], false),
            Some("stage1_split_step")
        );
        assert_eq!(
            stage_one_shape_reason(SpreadMode::Ltr, [navigation(1)], true),
            None
        );
        assert_eq!(
            stage_one_shape_reason(SpreadMode::Single, [navigation(1)], true),
            Some("stage1_cover_or_single_companion")
        );
        assert_eq!(
            stage_one_shape_reason(SpreadMode::Ltr, [navigation(1), navigation(2)], true),
            Some("stage1_cover_or_single_companion")
        );
        assert_eq!(
            stage_one_shape_reason(SpreadMode::SplitRtl, [navigation(1)], true),
            Some("stage1_split_step")
        );
    }

    #[test]
    fn partial_leaf_receipt_cannot_complete_navigation_even_with_every_source_resident() {
        let ctx = egui::Context::default();
        let tex = ctx.load_texture(
            "partial-navigation-proof",
            egui::ColorImage::filled([4, 4], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let painted = unit(&ctx, tex, 1);
        let page = &painted.pages[0];
        let sources = FsNavigatorTextureSources {
            pdf_demand_rects: Vec::new(),
            pages: vec![FsNavigatorTextureSource {
                occurrence: page.occurrence,
                resource: page.resource.clone(),
                provenance: FsDisplayUnitPageProvenance::Live,
            }],
            submission: FsDisplayUnitSubmission::Unsubmitted,
        };
        let mut proof = flat_receipt(destination(1), &ctx, &painted.pages, true);
        assert!(proof.matches_sources(destination(1), &sources));
        proof.curl = true;
        assert!(!proof.matches_sources(destination(1), &sources));
    }
}

impl App {
    pub(super) fn page_turn_has_continuation(&self) -> bool {
        matches!(
            self.page_turn_presentation.state,
            PresentationState::Completing {
                continuation: Some(_),
                ..
            }
        )
    }
}
