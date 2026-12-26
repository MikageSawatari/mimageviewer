//! Non-blocking coordinator for the sidecar recovery that precedes first display.
//!
//! The worker engine lives in `sidecar` / `sidecar_import`. This module owns the
//! App-global request identity and the continuation that starts DB hydration and
//! thumbnail workers only after recovery reaches a terminal state.

use super::*;
use std::sync::mpsc::{Receiver, TryRecvError};

#[cfg(test)]
#[path = "edit_preview_import_tests.rs"]
mod edit_preview_import_tests;
#[cfg(test)]
#[path = "edit_preview_retention_tests.rs"]
mod edit_preview_retention_tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RootInputGatePass(u64);

#[derive(Clone, Copy)]
pub(super) struct StartedSidecarViewportInput {
    pass: RootInputGatePass,
    cancel_close: bool,
}

/// Only viewport input may wait for the root gate. Mounted-context gestures
/// always end where the restore starts, before that context can be unmounted.
#[derive(Default)]
pub(super) enum RootInputGate {
    #[default]
    OutsidePass,
    Before {
        pass: RootInputGatePass,
        sanitize: Option<StartedSidecarViewportInput>,
    },
    Passed(RootInputGatePass),
}

#[cfg(test)]
#[path = "browser818_selection_tests.rs"]
mod browser818_selection_tests;

#[cfg(all(test, windows))]
#[path = "browser818_activation_tests.rs"]
mod browser818_activation_tests;

#[cfg(test)]
thread_local! {
    static IMPORT_STARTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
#[cfg(test)]
pub(super) fn import_starts_for_test() -> usize {
    IMPORT_STARTS.with(std::cell::Cell::get)
}

const SIDECAR_WRITER_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
// User perf logs: ordinary waits reach ~350 ms and post-load frames take 50–140 ms.
// 100 ms could flash the full-viewport backdrop for a few frames; report waits above 500 ms.
pub(crate) const SIDECAR_RESTORE_MODAL_GRACE: std::time::Duration =
    std::time::Duration::from_millis(500);

/// Request-owned telemetry only; never drives restore phases, polling or input gates.
#[derive(Default)]
pub(crate) struct SidecarModalObservation {
    record: std::cell::Cell<ModalObservationState>,
}

#[derive(Clone, Copy, Default)]
enum ModalObservationState {
    #[default]
    Unseen,
    Candidate(ModalPaint),
    Shown,
}

#[derive(Clone, Copy)]
struct ModalPaint {
    ms: f64,
    source: &'static str,
    phase: &'static str,
    request_id: u64,
    seq: u64,
}

impl SidecarModalObservation {
    #[cfg(test)]
    pub(super) fn is_unseen(&self) -> bool {
        matches!(self.record.get(), ModalObservationState::Unseen)
    }

    #[cfg(test)]
    pub(super) fn has_candidate(&self) -> bool {
        matches!(self.record.get(), ModalObservationState::Candidate(_))
    }

    pub(crate) fn offer_paint(
        &self,
        started_at: std::time::Instant,
        source: &'static str,
        phase: &'static str,
        request_id: u64,
        seq: u64,
    ) {
        if !modal_perf_enabled() || !matches!(self.record.get(), ModalObservationState::Unseen) {
            return;
        }
        self.record
            .set(ModalObservationState::Candidate(ModalPaint {
                ms: started_at.elapsed().as_secs_f64() * 1000.0,
                source,
                phase,
                request_id,
                seq,
            }));
    }

    pub(crate) fn confirm_paint(&self, ctx: &egui::Context) {
        if !modal_perf_enabled() {
            return;
        }
        let ModalObservationState::Candidate(paint) = self.record.get() else {
            return;
        };
        if ctx.will_discard() {
            self.record.set(ModalObservationState::Unseen);
            return;
        }
        self.record.set(ModalObservationState::Shown);
        emit_modal_perf(
            "sli_sidecar_modal_shown",
            paint.seq,
            &[
                ("source", paint.source.into()),
                ("phase", paint.phase.into()),
                ("request_id", paint.request_id.into()),
                ("ms", paint.ms.into()),
            ],
        );
    }

    pub(crate) fn record_import(&self, seq: u64, started_at: std::time::Instant) {
        if !modal_perf_enabled() {
            return;
        }
        emit_modal_perf(
            "sli_sidecar_import",
            seq,
            &[
                ("ms", (started_at.elapsed().as_secs_f64() * 1000.0).into()),
                (
                    "modal_shown",
                    matches!(self.record.get(), ModalObservationState::Shown).into(),
                ),
            ],
        );
    }
}

fn modal_perf_enabled() -> bool {
    #[cfg(test)]
    if MODAL_PERF_CAPTURE.with(|capture| capture.borrow().is_some()) {
        return true;
    }
    crate::perf::is_enabled()
}

fn emit_modal_perf(kind: &str, seq: u64, fields: &[(&str, serde_json::Value)]) {
    #[cfg(test)]
    if MODAL_PERF_CAPTURE.with(|capture| {
        let mut capture = capture.borrow_mut();
        let Some(events) = capture.as_mut() else {
            return false;
        };
        let mut event = serde_json::json!({"kind": kind, "seq": seq});
        for (key, value) in fields {
            event[*key] = value.clone();
        }
        events.push(event);
        true
    }) {
        return;
    }
    crate::perf::event("nav", kind, None, seq, fields);
}

#[cfg(test)]
thread_local! {
    static MODAL_PERF_CAPTURE: std::cell::RefCell<Option<Vec<serde_json::Value>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(super) struct ModalPerfCapture;

#[cfg(test)]
impl ModalPerfCapture {
    pub(super) fn new() -> Self {
        MODAL_PERF_CAPTURE.with(|capture| {
            assert!(capture.borrow().is_none());
            *capture.borrow_mut() = Some(Vec::new());
        });
        Self
    }
    pub(super) fn events(&self) -> Vec<serde_json::Value> {
        MODAL_PERF_CAPTURE.with(|capture| capture.borrow().as_ref().unwrap().clone())
    }
}

#[cfg(test)]
impl Drop for ModalPerfCapture {
    fn drop(&mut self) {
        MODAL_PERF_CAPTURE.with(|capture| *capture.borrow_mut() = None);
    }
}

#[cfg(test)]
pub(super) fn warm_modal_for_test(ctx: &egui::Context) {
    let mut visible = false;
    for _ in 0..2 {
        ctx.run_pass(Default::default(), |ctx| {
            visible = crate::ui_dialogs::sidecar_restore::draw_sidecar_restore_modal(
                ctx,
                SidecarRestorePresentation {
                    heading: "heading",
                    detail: "detail",
                },
            );
        })
        .drop_without_applying_deltas();
    }
    assert!(
        visible,
        "prepare a genuinely visible Area before offering a candidate"
    );
}
const SIDECAR_REUSE_MAX_FOLDERS: usize = 4;
const SIDECAR_REUSE_TOTAL_BYTES: u64 = 256 * 1024 * 1024;
const _: () = assert!(SIDECAR_REUSE_MAX_FOLDERS > 0);
const _: () = assert!(crate::sidecar_import::MAX_PROOF_BYTES <= SIDECAR_REUSE_TOTAL_BYTES);

/// App-global immutable proofs, separate from writable `App.sidecars` owners.
/// Old Arc payloads are returned to the caller for worker-side retirement.
#[derive(Default)]
pub(crate) struct SidecarProbeReuseCache {
    entries: std::collections::VecDeque<Arc<crate::sidecar_import::SidecarProbeProof>>,
    estimated_bytes: u64,
}

impl SidecarProbeReuseCache {
    /// Return the normalized-folder slot without declaring a reuse hit or
    /// updating LRU recency. The Checking worker owns the exact raw path,
    /// data-directory, and family decision; only an adopted publish is a hit.
    fn candidate(&self, folder: &Path) -> Option<Arc<crate::sidecar_import::SidecarProbeProof>> {
        let folder_key = crate::adjustment_db::normalize_path(folder);
        self.entries
            .iter()
            .find(|proof| proof.folder_key() == folder_key)
            .map(Arc::clone)
    }

    fn publish(
        &mut self,
        proof: Arc<crate::sidecar_import::SidecarProbeProof>,
    ) -> Vec<Arc<crate::sidecar_import::SidecarProbeProof>> {
        let mut retired = Vec::new();
        if let Some(index) = self
            .entries
            .iter()
            .position(|old| old.folder_key() == proof.folder_key())
        {
            let old = self.entries.remove(index).expect("matching proof exists");
            self.estimated_bytes -= old.estimated_heap_bytes();
            if !Arc::ptr_eq(&old, &proof) {
                retired.push(old);
            }
        }
        while self.entries.len() >= SIDECAR_REUSE_MAX_FOLDERS
            || self
                .estimated_bytes
                .saturating_add(proof.estimated_heap_bytes())
                > SIDECAR_REUSE_TOTAL_BYTES
        {
            let old = self
                .entries
                .pop_front()
                .expect("proof itself fits the budget");
            self.estimated_bytes -= old.estimated_heap_bytes();
            retired.push(old);
        }
        self.estimated_bytes += proof.estimated_heap_bytes();
        self.entries.push_back(proof);
        retired
    }

    fn remove_folder(
        &mut self,
        folder: &Path,
    ) -> Vec<Arc<crate::sidecar_import::SidecarProbeProof>> {
        let folder_key = crate::adjustment_db::normalize_path(folder);
        let mut retired = Vec::new();
        if let Some(index) = self
            .entries
            .iter()
            .position(|proof| proof.folder_key() == folder_key)
        {
            let old = self.entries.remove(index).expect("matching proof exists");
            self.estimated_bytes -= old.estimated_heap_bytes();
            retired.push(old);
        }
        retired
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum FirstDisplayAction {
    None,
    AutoFullscreenFolder,
    Zip {
        has_foreign_archives: bool,
    },
    ArchiveBook(super::DeferredFsReopen),
    WarmPdf,
    Pdf {
        pages: crate::pdf_loader::PdfEnumerateResult,
        password: Option<super::PdfOpenPassword>,
    },
}

pub(crate) struct SidecarLoadContinuation {
    pub(crate) auto_aspect_reset_cause: crate::auto_aspect::AutoAspectResetCause,
    pub(super) viewer_adoption: super::ViewerOpenAdoption,
    pub(super) navigation_after_hydration: Option<super::MainListAfterHydration>,
    /// Accepted folder maintenance travels with this continuation to its new worker queue.
    /// Dropping a superseded continuation also drops the work and its catalog admission.
    pub(super) audio_art_prune: Option<crate::thumb_loader::LoadRequest>,
    pub(super) first_display_action: FirstDisplayAction,
    pub(super) restore_intent: super::StartupListIntent,
    /// Initial geometry seed captured from the accepted list's session position.
    /// Travels with this exact hydration continuation; StartupListIntent remains independent.
    pub(super) auto_aspect_seed: Option<crate::auto_aspect_cache::AutoAspectCacheEntry>,
    pub(super) source_path: PathBuf,
    /// Captured from the same metadata read that initialized folder-watch state. Extensions are
    /// not source kinds: a real directory may legitimately be named `photos.zip`.
    pub(super) source_is_directory: bool,
    pub(super) prepared_subfolder: Option<subfolder_expansion::PreparedSubfolderMetadata>,
    pub(super) prepared_page_edits: Option<(
        super::page_edit_snapshot::PageEditSnapshot,
        super::page_edit_snapshot::PageEditProjection,
    )>,
    pub(super) prepared_aggregate: Option<subfolder_expansion::PreparedAggregateMetadata>,
    pub(super) catalog_existing_keys: HashSet<String>,
    pub(super) video_items: Vec<(usize, PathBuf, u64)>,
    pub(super) sli_seq: u64,
    pub(super) sli_t0: std::time::Instant,
    pub(super) items_len: usize,
    pub(super) detached_physical: bool,
    pub(super) tx: mpsc::Sender<ThumbMsg>,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) restore_started_at: std::time::Instant,
}

impl SidecarLoadContinuation {
    fn fullscreen_reopen_pending(&self) -> bool {
        matches!(
            self.first_display_action,
            FirstDisplayAction::ArchiveBook(_)
        ) || match &self.navigation_after_hydration {
            Some(super::MainListAfterHydration::Dfs { continuation, .. }) => {
                continuation.fullscreen
            }
            Some(super::MainListAfterHydration::CollectionNavigation { owner, .. }) => {
                owner.reopens_fullscreen()
            }
            Some(
                super::MainListAfterHydration::DirectMedia { .. }
                | super::MainListAfterHydration::RequiredFullscreen { .. }
                | super::MainListAfterHydration::DeferredReopen { .. },
            ) => true,
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RequiredAction {
    Import { edits: bool },
    ClearMissingMarkers,
    Resume,
    Reprobe,
    RefreshCache,
}

struct Common {
    request_id: u64,
    modal_observation: SidecarModalObservation,
    /// Presentation grace starts with the typed restore owner.  It never delays the
    /// quiescence/probe state machine or relaxes its input gate.
    started_at: std::time::Instant,
    target_context: ViewerContextId,
    items_generation: u64,
    folder: PathBuf,
    data_dir: PathBuf,
    families: crate::sidecar_import::ImportFamilies,
    tag_item_keys: Vec<String>,
    source_path: Option<PathBuf>,
    continuation: ContinuationOwner,
    deferred_fullscreen: Option<DeferredFullscreen>,
    favorite_failures: Vec<crate::favorite_view_state::FavoriteViewStoreCommand>,
    warning: Option<String>,
    source_change_reprobe: bool,
    book_restore: Option<super::spread_shift_owner::ViewerBookRestore>,
    /// A main-context folder transition historically flushed and dropped every old sidecar
    /// cache value. Checking leaves them live while its worker owns immutable reservations;
    /// successful completion evicts only exact captured clean owners, while detached opens and
    /// failed flushes keep the live cache unchanged.
    clear_sidecar_cache_after_flush: bool,
    effects: RestoreEffects,
}

#[cfg(test)]
#[path = "../ui_fullscreen/in_page_scroll/sidecar_landing_tests.rs"]
mod scroll_landing_tests;

struct DeferredFullscreen {
    viewer_adoption: super::ViewerOpenAdoption,
    idx: usize,
    trigger: HistoryTrigger,
    item_key: String,
    requested_materialization: FsOpenMaterialization,
    load_contract: FsPageLoadContract,
    metadata_boundary: FsMetadataBoundary,
    resume_notice: Option<BookResumeNotice>,
    landing: Option<crate::ui_fullscreen::FsPageLanding>,
    slideshow_purpose: Option<super::book_composition_permission::BookTargetPurpose>,
}

impl DeferredFullscreen {
    fn matches_item(&self, items: &[GridItem]) -> bool {
        items
            .get(self.idx)
            .is_some_and(|item| item.perf_key() == self.item_key)
    }
}

#[derive(Default)]
pub(super) enum IndexOnlyAfterPrepare {
    #[default]
    None,
    OpenArchiveBook(DeferredFsReopen),
}

enum ContinuationOwner {
    Live(SidecarLoadContinuation),
    IndexOnly {
        cancel: Arc<AtomicBool>,
        after_prepare: IndexOnlyAfterPrepare,
    },
    Discarded {
        cancel: Arc<AtomicBool>,
    },
}

impl ContinuationOwner {
    fn cancel(&self) -> &Arc<AtomicBool> {
        match self {
            Self::Live(continuation) => &continuation.cancel,
            Self::IndexOnly { cancel, .. } | Self::Discarded { cancel } => cancel,
        }
    }

    fn discard(&mut self) -> bool {
        let cancel = Arc::clone(self.cancel());
        cancel.store(true, Ordering::Relaxed);
        let was_live = matches!(self, Self::Live(_) | Self::IndexOnly { .. });
        if was_live {
            *self = Self::Discarded { cancel };
        }
        was_live
    }

    fn take_live(self) -> Option<SidecarLoadContinuation> {
        match self {
            Self::Live(continuation) => Some(continuation),
            Self::IndexOnly { .. } | Self::Discarded { .. } => None,
        }
    }
}

impl Common {
    fn discard_target(&mut self) -> bool {
        self.deferred_fullscreen = None;
        self.continuation.discard()
    }
}

struct Checking {
    reservations: Option<crate::sidecar::SidecarFlushReservations>,
    rx: Receiver<CheckingWorkerResult>,
    handle: Option<std::thread::JoinHandle<()>>,
    /// The worker may publish its result before its thread has fully returned. Keep that result
    /// owned here until `JoinHandle::is_finished()` proves a normal-frame join cannot wait.
    terminal: Option<Result<CheckingWorkerResult, String>>,
}

struct CheckingWorkerResult {
    flush: Result<crate::sidecar::SidecarFlushReport, String>,
    probe: Option<crate::sidecar_import::SidecarImportProbe>,
    proof_candidate: Option<Arc<crate::sidecar_import::SidecarProbeProof>>,
    reuse: crate::sidecar_import::SidecarProbeReuseOutcome,
}

/// A test-owned delivery relay for one restore request. The worker and the
/// production state machine are unchanged; only the receive boundary is held.
#[cfg(test)]
pub(super) struct SidecarCheckingRelay {
    state: std::cell::RefCell<SidecarCheckingRelayState>,
}

#[cfg(test)]
#[derive(Default)]
struct SidecarCheckingRelayState {
    held: Option<Result<CheckingWorkerResult, String>>,
    captured: bool,
    released: bool,
}

#[cfg(test)]
impl SidecarCheckingRelay {
    pub(super) fn new() -> std::rc::Rc<Self> {
        std::rc::Rc::new(Self {
            state: std::cell::RefCell::new(SidecarCheckingRelayState::default()),
        })
    }

    pub(super) fn captured(&self) -> bool {
        self.state.borrow().captured
    }

    pub(super) fn release(&self) {
        self.state.borrow_mut().released = true;
    }

    fn route(&self, terminal: &mut Option<Result<CheckingWorkerResult, String>>) -> bool {
        let mut state = self.state.borrow_mut();
        if state.released {
            if terminal.is_none() {
                *terminal = state.held.take();
            }
            return false;
        }
        if let Some(result) = terminal.take() {
            assert!(
                state.held.is_none(),
                "one relay owns one checking completion"
            );
            state.held = Some(result);
            state.captured = true;
        }
        state.held.is_some()
    }
}

struct Quiescing {
    local_adjust_fence: LocalAdjustFence,
    favorite_started: bool,
}

enum LocalAdjustFence {
    NotStarted,
    Waiting(crossbeam_channel::Receiver<()>),
    Reached,
}

enum RunningWorkerResult {
    Warning(Box<RunningWorkerResult>, String),
    Import(Result<crate::sidecar_import::SidecarImportCompletion, String>),
    MarkerClear(crate::sidecar_import::MissingMarkerClearCompletion),
    SourceChanged(String),
}

struct Running {
    rx: Receiver<RunningWorkerResult>,
}

struct CacheRefreshing {
    rx: Receiver<CacheRefreshCompletion>,
    mode: CacheRefreshMode,
}

#[derive(Clone, Copy)]
enum CacheRefreshMode {
    SidecarOnly,
    RecoverUnknownCommit,
}

struct CacheRefreshCompletion {
    sidecar: CacheRefreshResult,
    recovered_db_state: Option<Result<RecoveredDbState, String>>,
    warning: Option<String>,
}

struct RecoveredDbState {
    edit_rollup: Option<EditRollupSnapshot>,
    tag_cache: Option<std::collections::HashMap<String, Vec<String>>>,
}

enum CacheRefreshResult {
    Current(crate::sidecar::SidecarFile),
    Disabled {
        sidecar: crate::sidecar::SidecarFile,
        error: String,
    },
}

#[derive(Default)]
struct RestoreEffects {
    edits_changed: bool,
    tags_changed: bool,
    comic_changed: bool,
    edit_delta: crate::sidecar_import::EditImportDelta,
    tag_delta: Vec<(String, Vec<String>)>,
    edit_rollup: Option<EditRollupSnapshot>,
    tag_cache: Option<std::collections::HashMap<String, Vec<String>>>,
}

impl RestoreEffects {
    fn merge(&mut self, other: Self) {
        self.edits_changed |= other.edits_changed;
        self.tags_changed |= other.tags_changed;
        self.comic_changed |= other.comic_changed;
        self.edit_delta.adjusted.extend(other.edit_delta.adjusted);
        self.edit_delta.masked.extend(other.edit_delta.masked);
        self.edit_delta.concealed.extend(other.edit_delta.concealed);
        self.edit_delta
            .local_adjusted
            .extend(other.edit_delta.local_adjusted);
        self.edit_delta.cropped.extend(other.edit_delta.cropped);
        self.edit_delta.comic.extend(other.edit_delta.comic);
        self.tag_delta.extend(other.tag_delta);
        if other.edit_rollup.is_some() {
            self.edit_rollup = other.edit_rollup;
        }
        if other.tag_cache.is_some() {
            self.tag_cache = other.tag_cache;
        }
    }
}

type EditRollupSnapshot = crate::metadata_transfer::ImportPageStateSnapshot;

struct RestoreTerminal {
    sidecar: Option<crate::sidecar::SidecarFile>,
    effects: RestoreEffects,
    source_changed: Option<String>,
    warning: Option<String>,
}

enum PageIndexContinuation {
    RestoreSidecar,
    ResumeDisplay,
    PrepareOnly(PageIndexPublication),
}

#[derive(Clone, Copy)]
enum PageIndexPublication {
    CurrentListing,
    SnapshotListView,
}

struct PreparingPageIndex {
    rx: Receiver<super::file_type_resume::PreparedPageIdentityIndex>,
    next: PageIndexContinuation,
}

enum Phase {
    PreparingPageIndex(PreparingPageIndex),
    Checking(Checking),
    Quiescing(Quiescing),
    Running(Running),
    CacheRefreshing(CacheRefreshing),
    Resuming,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PhaseName {
    Checking,
    Quiescing,
    Running,
    CacheRefreshing,
    Resuming,
}

impl Phase {
    fn name(&self) -> PhaseName {
        match self {
            Self::PreparingPageIndex(_) => PhaseName::Resuming,
            Self::Checking(_) => PhaseName::Checking,
            Self::Quiescing(_) => PhaseName::Quiescing,
            Self::Running(_) => PhaseName::Running,
            Self::CacheRefreshing(_) => PhaseName::CacheRefreshing,
            Self::Resuming => PhaseName::Resuming,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SidecarRestorePresentation {
    pub(crate) heading: &'static str,
    pub(crate) detail: &'static str,
}

fn presentation_for_phase(phase: PhaseName) -> SidecarRestorePresentation {
    match phase {
        PhaseName::Checking => SidecarRestorePresentation {
            heading: "保存されている設定を確認中",
            detail: "保存されている設定を確認しています。",
        },
        PhaseName::Quiescing => SidecarRestorePresentation {
            heading: "保存中の設定を確定中",
            detail: "保存中の変更が完了するまで待っています。",
        },
        PhaseName::Running => SidecarRestorePresentation {
            heading: "サイドカーから設定を復元中",
            detail: "保存されていた設定を読み込んでいます。",
        },
        PhaseName::CacheRefreshing => SidecarRestorePresentation {
            heading: "保存されている設定を再確認中",
            detail: "現在のファイル状態を確認しています。",
        },
        PhaseName::Resuming => SidecarRestorePresentation {
            heading: "表示を準備中",
            detail: "確認済みの設定を表示へ反映しています。",
        },
    }
}

enum CheckingPoll {
    Pending,
    Complete(Result<CheckingWorkerResult, String>),
}

fn quiescence_barrier_ready(
    local_fence_reached: bool,
    local_pending_empty: bool,
    favorite_busy_before_drain: bool,
    conflicting_work: bool,
) -> bool {
    local_fence_reached && local_pending_empty && !favorite_busy_before_drain && !conflicting_work
}

fn poll_checking_worker(
    checking: &mut Checking,
    #[cfg(test)] relay: Option<&SidecarCheckingRelay>,
) -> CheckingPoll {
    #[cfg(test)]
    if relay.is_some_and(|relay| relay.route(&mut checking.terminal)) {
        return CheckingPoll::Pending;
    }
    if checking.terminal.is_none() {
        checking.terminal = match checking.rx.try_recv() {
            Ok(result) => Some(Ok(result)),
            Err(TryRecvError::Disconnected) => Some(Err(
                "sidecar restore checking result channel disconnected".into(),
            )),
            Err(TryRecvError::Empty) => None,
        };
    }

    #[cfg(test)]
    if relay.is_some_and(|relay| relay.route(&mut checking.terminal)) {
        return CheckingPoll::Pending;
    }

    let Some(handle) = checking.handle.as_ref() else {
        return CheckingPoll::Complete(Err(
            "sidecar restore checking worker handle is missing".into()
        ));
    };
    if !handle.is_finished() {
        return CheckingPoll::Pending;
    }

    let join = checking
        .handle
        .take()
        .expect("checking worker handle checked above")
        .join()
        .map_err(|_| "sidecar restore checking worker panicked".to_string());
    if let Err(error) = join {
        return CheckingPoll::Complete(Err(error));
    }
    if checking.terminal.is_none() {
        checking.terminal = Some(checking.rx.try_recv().map_err(|error| {
            format!("sidecar restore checking result unavailable after worker exit: {error}")
        }));
    }
    CheckingPoll::Complete(
        checking
            .terminal
            .take()
            .expect("finished checking worker has a terminal channel outcome"),
    )
}

pub(crate) struct SidecarRestoreState {
    common: Common,
    phase: Phase,
    #[cfg(test)]
    checking_relay: Option<std::rc::Rc<SidecarCheckingRelay>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReuseProofApply {
    PublishCandidate,
    PreserveExisting,
    EvictExisting,
}

fn reuse_proof_apply(
    reuse: crate::sidecar_import::SidecarProbeReuseOutcome,
    request_adopted: bool,
    has_candidate: bool,
    publish_admitted: bool,
    invalidated: bool,
) -> ReuseProofApply {
    if invalidated {
        return ReuseProofApply::EvictExisting;
    }
    if request_adopted && has_candidate && publish_admitted {
        return ReuseProofApply::PublishCandidate;
    }
    if reuse.reused() {
        // The cache still owns the exact validated Arc. A late cancel or stale owner
        // retires only the worker candidate and must not promote its LRU position.
        return ReuseProofApply::PreserveExisting;
    }
    ReuseProofApply::EvictExisting
}

impl SidecarRestoreState {
    #[cfg(test)]
    pub(crate) fn dialog_stability_fixture_hold(
        &mut self,
    ) -> mpsc::Sender<super::file_type_resume::PreparedPageIdentityIndex> {
        self.common.started_at = std::time::Instant::now() - std::time::Duration::from_secs(10);
        self.hold_page_index_for_test()
    }
    #[cfg(test)]
    pub(super) fn has_live_continuation_for_test(&self) -> bool {
        matches!(&self.common.continuation, ContinuationOwner::Live(_))
    }

    #[cfg(test)]
    pub(super) fn diagnostic_for_test(&self) -> String {
        let phase = match self.phase {
            Phase::PreparingPageIndex(_) => "PreparingPageIndex",
            Phase::Checking(_) => "Checking",
            Phase::Quiescing(_) => "Quiescing",
            Phase::Running(_) => "Running",
            Phase::CacheRefreshing(_) => "CacheRefreshing",
            Phase::Resuming => "Resuming",
        };
        format!(
            "target={:?} generation={} phase={phase}",
            self.common.target_context, self.common.items_generation,
        )
    }

    // Keep a live hydration at an explicit receive boundary, without a worker
    // or elapsed-time dependency. The test owns the sender for the whole case.
    #[cfg(test)]
    pub(super) fn hold_page_index_for_test(
        &mut self,
    ) -> mpsc::Sender<super::file_type_resume::PreparedPageIdentityIndex> {
        assert!(matches!(self.phase, Phase::Resuming));
        assert!(matches!(
            self.common.continuation,
            ContinuationOwner::Live(_)
        ));
        let (tx, rx) = mpsc::channel();
        self.phase = Phase::PreparingPageIndex(PreparingPageIndex {
            rx,
            next: PageIndexContinuation::ResumeDisplay,
        });
        tx
    }

    #[cfg(test)]
    pub(super) fn viewer_open_adoption_for_test(&self) -> Option<ViewerOpenAdoption> {
        self.common
            .deferred_fullscreen
            .as_ref()
            .map(|deferred| deferred.viewer_adoption)
    }

    #[cfg(test)]
    pub(in crate::app) fn live_viewer_open_adoption_for_test(&self) -> Option<ViewerOpenAdoption> {
        match &self.common.continuation {
            ContinuationOwner::Live(continuation) => Some(continuation.viewer_adoption),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(in crate::app) fn live_first_display_is_auto_folder_for_test(&self) -> bool {
        matches!(
            &self.common.continuation,
            ContinuationOwner::Live(continuation)
                if matches!(continuation.first_display_action, FirstDisplayAction::AutoFullscreenFolder)
        )
    }

    #[cfg(all(test, windows))]
    pub(in crate::app) fn required_fullscreen_adoption_for_test(
        &self,
    ) -> Option<ViewerOpenAdoption> {
        match &self.common.continuation {
            ContinuationOwner::Live(continuation) => {
                match &continuation.navigation_after_hydration {
                    Some(super::MainListAfterHydration::RequiredFullscreen {
                        viewer_adoption,
                        ..
                    }) => Some(*viewer_adoption),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    pub(super) fn retire_grid_folder_navigation(&mut self, owner: ViewerContextId) -> bool {
        if self.common.target_context == owner
            && let ContinuationOwner::Live(continuation) = &mut self.common.continuation
            && matches!(&continuation.navigation_after_hydration,
                Some(super::MainListAfterHydration::Dfs { continuation, .. })
                    if continuation.mode.is_grid_traversal())
        {
            continuation.navigation_after_hydration = None;
            return true;
        }
        false
    }

    pub(super) fn folder_navigation_adoption_pending(&self, owner: ViewerContextId) -> bool {
        self.common.target_context == owner
            && matches!(&self.common.continuation, ContinuationOwner::Live(continuation)
                if matches!(continuation.navigation_after_hydration,
                    Some(super::MainListAfterHydration::Dfs { .. }
                        | super::MainListAfterHydration::DeferredReopen { .. })))
    }

    #[cfg(test)]
    pub(super) fn deferred_reopen_for_test(&self) -> Option<&super::DeferredFsReopen> {
        match &self.common.continuation {
            ContinuationOwner::Live(continuation) => match &continuation.navigation_after_hydration
            {
                Some(super::MainListAfterHydration::DeferredReopen { deferred, .. }) => {
                    Some(deferred)
                }
                _ => None,
            },
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) fn cancel_for_test(&self) -> Arc<AtomicBool> {
        Arc::clone(self.common.continuation.cancel())
    }

    #[cfg(test)]
    pub(super) fn elapse_modal_grace_for_test(&mut self) {
        self.common.started_at = std::time::Instant::now() - SIDECAR_RESTORE_MODAL_GRACE;
    }

    #[cfg(test)]
    pub(super) fn reset_modal_grace_for_test(&mut self) {
        self.common.started_at = std::time::Instant::now() + std::time::Duration::from_secs(60);
    }

    #[cfg(test)]
    pub(super) fn connection_request_ids_for_test(&self) -> (u64, Option<u64>) {
        (
            self.common.request_id,
            self.common
                .book_restore
                .as_ref()
                .map(|restore| restore.open_id_for_test()),
        )
    }
    pub(super) fn defer_main_list_action(
        &mut self,
        action: super::MainListAfterHydration,
    ) -> Result<(), super::MainListAfterHydration> {
        if let ContinuationOwner::Live(continuation) = &mut self.common.continuation {
            if (matches!(&action, super::MainListAfterHydration::Dfs { continuation, .. }
                if continuation.mode.book_position().is_some_and(super::BookOpenPosition::is_last))
                || matches!(&action, super::MainListAfterHydration::DeferredReopen { deferred, .. }
                    if deferred.position.is_last()))
                && matches!(
                    continuation.first_display_action,
                    FirstDisplayAction::AutoFullscreenFolder | FirstDisplayAction::ArchiveBook(_)
                )
            {
                // The accepted book navigation owns this load's first display.
                // ZIP/PDF preparation tails are kept; only a competing open is replaced.
                continuation.first_display_action = FirstDisplayAction::None;
            }
            continuation.navigation_after_hydration = Some(action);
            Ok(())
        } else {
            Err(action)
        }
    }

    pub(crate) fn target_context(&self) -> ViewerContextId {
        self.common.target_context
    }

    pub(crate) fn target_matches(&self, context: ViewerContextId, generation: u64) -> bool {
        self.common.target_context == context && self.common.items_generation == generation
    }

    pub(crate) fn defer_fullscreen_with_landing(
        &mut self,
        context: ViewerContextId,
        generation: u64,
        idx: usize,
        trigger: HistoryTrigger,
        item_key: String,
        requested_materialization: FsOpenMaterialization,
        load_contract: FsPageLoadContract,
        metadata_boundary: FsMetadataBoundary,
        resume_notice: Option<BookResumeNotice>,
        viewer_adoption: super::ViewerOpenAdoption,
        landing: Option<crate::ui_fullscreen::FsPageLanding>,
    ) -> bool {
        if !self.target_matches(context, generation) {
            return false;
        }
        if let ContinuationOwner::IndexOnly { after_prepare, .. } = &mut self.common.continuation {
            // A manual exact page open supersedes the automatic book demand.
            *after_prepare = IndexOnlyAfterPrepare::None;
        }
        if let ContinuationOwner::Live(continuation) = &mut self.common.continuation {
            // A newer exact demand replaces an earlier exact hydration action, rather
            // than leaving two owners that can each publish a different fullscreen.
            if matches!(&continuation.navigation_after_hydration,
                Some(MainListAfterHydration::DirectMedia { viewer_adoption: prior, .. }
                    | MainListAfterHydration::RequiredFullscreen { viewer_adoption: prior, .. })
                    if viewer_adoption.owns_file_selection() || prior.owns_file_selection())
            {
                continuation.navigation_after_hydration = None;
            }
        }
        if let ContinuationOwner::Live(continuation) = &mut self.common.continuation
            && (matches!(
                continuation.first_display_action,
                FirstDisplayAction::ArchiveBook(_)
            ) || ((viewer_adoption.is_main_new() || viewer_adoption.owns_file_selection())
                && matches!(
                    continuation.first_display_action,
                    FirstDisplayAction::AutoFullscreenFolder
                )))
        {
            continuation.first_display_action = FirstDisplayAction::None;
        }
        self.common.deferred_fullscreen = Some(DeferredFullscreen {
            viewer_adoption,
            idx,
            trigger,
            item_key,
            requested_materialization,
            load_contract,
            metadata_boundary,
            resume_notice,
            landing,
            slideshow_purpose: None,
        });
        true
    }

    pub(crate) fn presentation(&self) -> SidecarRestorePresentation {
        presentation_for_phase(self.phase.name())
    }

    pub(crate) fn modal_delay_remaining(&self, now: std::time::Instant) -> std::time::Duration {
        SIDECAR_RESTORE_MODAL_GRACE
            .saturating_sub(now.saturating_duration_since(self.common.started_at))
    }

    pub(crate) fn confirm_modal_paint(&self, ctx: &egui::Context) {
        self.common.modal_observation.confirm_paint(ctx);
    }

    pub(crate) fn offer_modal_paint(&self) {
        let seq = match &self.common.continuation {
            ContinuationOwner::Live(continuation) => continuation.sli_seq,
            _ => 0,
        };
        self.common.modal_observation.offer_paint(
            self.common.started_at,
            "sidecar_restore",
            match self.phase {
                Phase::PreparingPageIndex(_) => "PreparingPageIndex",
                Phase::Checking(_) => "Checking",
                Phase::Quiescing(_) => "Quiescing",
                Phase::Running(_) => "Running",
                Phase::CacheRefreshing(_) => "CacheRefreshing",
                Phase::Resuming => "Resuming",
            },
            self.common.request_id,
            seq,
        );
    }
}

impl App {
    pub(crate) fn sidecar_restore_modal_layer() -> egui::LayerId {
        egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("sidecar_restore_modal"),
        )
    }

    pub(crate) fn is_sidecar_restore_modal_widget(ctx: &egui::Context, widget: egui::Id) -> bool {
        ctx.read_response(widget)
            .is_some_and(|response| response.layer_id == Self::sidecar_restore_modal_layer())
    }

    /// A global memory change supersedes only the shift dependency of an unopened Book.
    /// Its original resume cutoff remains mandatory; an already shown sibling keeps its session.
    pub(super) fn refresh_pending_book_shift_memory_policy(&mut self) {
        let availability = self.pairing_edit_availability();
        if let Some(restore) = self
            .sidecar_restore
            .as_mut()
            .and_then(|state| state.common.book_restore.as_mut())
        {
            restore.refresh_memory_policy(
                self.spread_shift_settings_generation,
                self.settings.remember_spread_shift_per_book,
                self.spread_shift_service.as_ref(),
                availability,
            );
        }
    }
    #[cfg(test)]
    pub(super) fn attach_sidecar_checking_relay_for_test(
        &mut self,
        relay: std::rc::Rc<SidecarCheckingRelay>,
    ) {
        let state = self
            .sidecar_restore
            .as_mut()
            .expect("a restore request must exist before attaching its receive relay");
        assert!(
            state.checking_relay.is_none(),
            "one relay per restore request"
        );
        state.checking_relay = Some(relay);
    }
    fn retire_sidecar_probe_proofs(
        &mut self,
        proofs: impl IntoIterator<Item = Arc<crate::sidecar_import::SidecarProbeProof>>,
    ) {
        self.retire_smart_folder_payloads(
            proofs
                .into_iter()
                .map(|proof| Box::new(proof) as smart_folder::RetiredSmartFolderPayload),
        );
    }

    fn clear_sidecar_probe_reuse(&mut self, folder: &Path) {
        let retired = self.sidecar_probe_reuse.remove_folder(folder);
        self.retire_sidecar_probe_proofs(retired);
    }

    pub(crate) fn sidecar_restore_active(&self) -> bool {
        self.sidecar_restore.is_some() || self.spread_shift.retained_readoption_pending()
    }

    pub(super) fn sidecar_restore_blocks_edit_preview_save(&self, item_key: &str) -> bool {
        let Some(state) = self.sidecar_restore.as_ref() else {
            return false;
        };
        // Partial commits can retain effects through a re-probe or cache refresh.
        let pending_edits =
            state.common.effects.edits_changed || state.common.effects.edit_rollup.is_some();
        if !state.common.families.edits
            || !(matches!(
                &state.phase,
                Phase::Running(_)
                    | Phase::CacheRefreshing(CacheRefreshing {
                        mode: CacheRefreshMode::RecoverUnknownCommit,
                        ..
                    })
            ) || pending_edits)
        {
            return false;
        }
        let folder = crate::adjustment_db::normalize_path(&state.common.folder);
        let prefix = format!("{}/", folder.trim_end_matches('/'));
        item_key.starts_with(&prefix)
    }

    /// Index-only preparation follows an already-installed list. It gates exact page opens,
    /// but has no hydration continuation in which to replay list/cursor adoption.
    pub(super) fn sidecar_restore_list_adoption_blocked(&self) -> bool {
        self.sidecar_restore.as_ref().is_some_and(|state| {
            !matches!(
                state.common.continuation,
                ContinuationOwner::IndexOnly { .. }
            )
        })
    }

    pub(super) fn defer_startup_list_adoption(
        &mut self,
        intent: &super::StartupListIntent,
    ) -> bool {
        let Some(state) = self.sidecar_restore.as_mut() else {
            return false;
        };
        if let ContinuationOwner::Live(continuation) = &mut state.common.continuation {
            continuation.restore_intent = intent.clone();
            true
        } else {
            // IndexOnly gates exact page opens, not list/cursor adoption. It has no
            // hydration continuation in which to retain and replay that intent.
            !matches!(
                state.common.continuation,
                ContinuationOwner::IndexOnly { .. }
            )
        }
    }

    /// Whether the currently projected viewer is the restore target.
    ///
    /// The coordinator and persistence barriers remain App-global, but only the target
    /// viewer owns the wait modal and semantic-input block. Independent native-video
    /// windows continue their normal event path while another context is restoring.
    pub(crate) fn sidecar_restore_blocks_projected_context(&self) -> bool {
        self.spread_shift.retained_readoption_pending()
            || self.sidecar_restore.as_ref().is_some_and(|state| {
                state.common.target_context == self.sidecar_restore_projected_context()
            })
    }

    /// Whether the mounted viewer owns an exact fullscreen reopen that is paused behind its
    /// sidecar restore continuation.
    ///
    /// This is deliberately narrower than `sidecar_restore_active`: an unrelated grid restore or
    /// sibling viewer must not keep a fullscreen navigation holdover alive. The generation and
    /// item identity checks also prevent a deferred request from surviving a replacement mount
    /// that happens to reuse the same numeric index.
    pub(crate) fn sidecar_restore_deferred_fullscreen_wait_active(&self) -> bool {
        self.sidecar_restore.as_ref().is_some_and(|state| {
            self.sidecar_restore_context_current(&state.common)
                && state
                    .common
                    .deferred_fullscreen
                    .as_ref()
                    .is_some_and(|deferred| deferred.matches_item(&self.items))
        })
    }

    /// Read the existing continuation, never a second latch for activation ownership.
    #[cfg(windows)]
    pub(super) fn sidecar_detached_still_resume_pending(
        &self,
        window_id: u64,
        command_activation: u64,
    ) -> bool {
        self.sidecar_restore.as_ref().is_some_and(|state| {
            self.sidecar_restore_context_current(&state.common)
                && !state.common.continuation.cancel().load(Ordering::Relaxed)
                && state
                    .common
                    .deferred_fullscreen
                    .as_ref()
                    .is_some_and(|deferred| {
                        deferred.viewer_adoption.resume_detached_still_window() == Some(window_id)
                            && deferred
                                .viewer_adoption
                                .resume_detached_still_command_activation()
                                == Some(command_activation)
                            && deferred.matches_item(&self.items)
                    })
        })
    }

    /// Unlike an arbitrary deferred page open, this accepted navigation continuation owns
    /// fullscreen intent itself. It needs no old-texture/navigation-holdover sentinel.
    pub(crate) fn sidecar_restore_navigation_fullscreen_wait_active(&self) -> bool {
        self.sidecar_restore.as_ref().is_some_and(|state| {
            self.sidecar_restore_context_current(&state.common)
                && match &state.common.continuation {
                    ContinuationOwner::Live(continuation) => continuation.items_len == self.items.len()
                        && !continuation.cancel.load(Ordering::Relaxed)
                        && continuation.fullscreen_reopen_pending()
                        && match &continuation.first_display_action {
                            FirstDisplayAction::ArchiveBook(deferred) => matches!(&deferred.target,
                                DeferredFsTarget::CurrentArchiveBook(target) if self.archive_book_target_is_current(target)),
                            _ => true,
                        },
                    ContinuationOwner::IndexOnly { cancel, after_prepare: IndexOnlyAfterPrepare::OpenArchiveBook(deferred) } =>
                        !cancel.load(Ordering::Relaxed) && match &deferred.target {
                            DeferredFsTarget::CurrentArchiveBook(target) => self.archive_book_target_is_current(target),
                            // The current index owner also retains navigation/root reopen
                            // requests. Their fullscreen intent needs no old-page sentinel;
                            // common already proves the context, source and generation.
                            _ => true,
                        },
                    _ => false,
                }
        })
    }

    /// A user playback stop consumes only this context's exact page request.
    pub(crate) fn cancel_shuffle_sidecar_page_open(&mut self) -> Option<usize> {
        let current = self
            .sidecar_restore
            .as_ref()
            .is_some_and(|state| self.sidecar_restore_context_current(&state.common));
        if !current {
            return None;
        }
        self.sidecar_restore
            .as_mut()
            .unwrap()
            .common
            .deferred_fullscreen
            .take()
            .map(|open| open.idx)
    }

    /// A true viewer close consumes only its reopen intent; accepted list hydration and its
    /// metadata/first-display maintenance still finish on the owning context.
    pub(super) fn cancel_sidecar_restore_fullscreen_reopen(&mut self) {
        let current = self
            .sidecar_restore
            .as_ref()
            .is_some_and(|state| self.sidecar_restore_context_current(&state.common));
        if !current {
            return;
        }
        let common = &mut self.sidecar_restore.as_mut().unwrap().common;
        #[cfg(windows)]
        let cancelled_resume = common.deferred_fullscreen.as_ref().and_then(|deferred| {
            Some((
                deferred.viewer_adoption.resume_detached_still_window()?,
                deferred
                    .viewer_adoption
                    .resume_detached_still_command_activation()?,
            ))
        });
        common.deferred_fullscreen = None;
        if let ContinuationOwner::IndexOnly { after_prepare, .. } = &mut common.continuation {
            *after_prepare = IndexOnlyAfterPrepare::None;
        }
        if let ContinuationOwner::Live(continuation) = &mut common.continuation
            && continuation.fullscreen_reopen_pending()
        {
            // Drop the DFS tail as well: queued navigation must not restart a closed viewer.
            continuation.navigation_after_hydration = None;
            if matches!(
                continuation.first_display_action,
                FirstDisplayAction::ArchiveBook(_)
            ) {
                continuation.first_display_action = FirstDisplayAction::None;
            }
        }
        #[cfg(windows)]
        if let Some((window_id, command_activation)) = cancelled_resume {
            self.detached_window_manager
                .discard_activating_detached_command(window_id, command_activation);
        }
    }

    /// A fresh detached media builder may publish the existing exact open while hydration
    /// prepares its first display. Only that live context's unchanged target is admitted.
    #[cfg(windows)]
    pub(super) fn sidecar_restore_deferred_media_target(&self, requested: &Path) -> Option<usize> {
        let state = self.sidecar_restore.as_ref()?;
        if !self.sidecar_restore_context_current(&state.common) {
            return None;
        }
        let ContinuationOwner::Live(continuation) = &state.common.continuation else {
            return None;
        };
        if !continuation.detached_physical
            || continuation.items_len != self.items.len()
            || continuation.cancel.load(Ordering::Relaxed)
        {
            return None;
        }
        let deferred = state.common.deferred_fullscreen.as_ref()?;
        if !deferred.matches_item(&self.items) {
            return None;
        }
        matches!(self.items.get(deferred.idx), Some(GridItem::Video(path) | GridItem::Audio(path))
            if crate::path_key::eq_keep_drive(path, requested))
        .then_some(deferred.idx)
    }

    /// The accepted detached book owns its first display until index/hydration completion.
    /// An ordinary grid, stale source, or discarded continuation cannot keep its shell alive.
    pub(crate) fn sidecar_restore_detached_auto_fullscreen_wait_active(&self) -> bool {
        self.sidecar_restore.as_ref().is_some_and(|state| {
            self.sidecar_restore_context_current(&state.common)
                && matches!(&state.common.continuation,
                    ContinuationOwner::Live(continuation)
                        if continuation.detached_physical
                            && match &continuation.first_display_action {
                                FirstDisplayAction::AutoFullscreenFolder => true,
                                FirstDisplayAction::ArchiveBook(deferred) => matches!(&deferred.target,
                                    DeferredFsTarget::CurrentArchiveBook(target) if self.archive_book_target_is_current(target)),
                                _ => false,
                            }
                            && continuation.items_len == self.items.len()
                            && !continuation.cancel.load(Ordering::Relaxed))
        })
    }

    #[cfg(windows)]
    pub(crate) fn sidecar_restore_target_window_id(&self) -> Option<u64> {
        self.sidecar_restore
            .as_ref()
            .and_then(|state| self.viewer_context_window(state.target_context()))
    }

    #[cfg(windows)]
    pub(crate) fn sidecar_restore_blocks_window(&self, window_id: u64) -> bool {
        self.sidecar_restore_target_window_id() == Some(window_id)
    }

    #[cfg(test)]
    pub(crate) fn activate_sidecar_restore_modal_for_test(&mut self, folder: PathBuf) {
        let target_context = self.sidecar_restore_projected_context();
        self.sidecar_restore = Some(Box::new(SidecarRestoreState {
            checking_relay: None,
            common: Common {
                modal_observation: SidecarModalObservation::default(),
                request_id: 1,
                started_at: std::time::Instant::now(),
                target_context,
                items_generation: self.items_generation,
                folder: folder.clone(),
                data_dir: folder.clone(),
                families: crate::sidecar_import::ImportFamilies {
                    edits: true,
                    tags: true,
                },
                tag_item_keys: Vec::new(),
                source_path: Some(folder),
                continuation: ContinuationOwner::Discarded {
                    cancel: Arc::new(AtomicBool::new(false)),
                },
                deferred_fullscreen: None,
                favorite_failures: Vec::new(),
                warning: None,
                source_change_reprobe: false,
                book_restore: None,
                clear_sidecar_cache_after_flush: false,
                effects: RestoreEffects::default(),
            },
            phase: Phase::Resuming,
        }));
    }

    #[cfg(test)]
    pub(crate) fn activate_live_sidecar_restore_for_test(
        &mut self,
        folder: PathBuf,
    ) -> Receiver<ThumbMsg> {
        let target_context = self.sidecar_restore_projected_context();
        let (tx, rx) = mpsc::channel();
        let started_at = std::time::Instant::now();
        self.sidecar_restore = Some(Box::new(SidecarRestoreState {
            checking_relay: None,
            common: Common {
                modal_observation: SidecarModalObservation::default(),
                request_id: 1,
                started_at,
                target_context,
                items_generation: self.items_generation,
                folder: folder.clone(),
                data_dir: folder.clone(),
                families: crate::sidecar_import::ImportFamilies {
                    edits: true,
                    tags: true,
                },
                tag_item_keys: Vec::new(),
                source_path: Some(folder.clone()),
                continuation: ContinuationOwner::Live(SidecarLoadContinuation {
                    auto_aspect_reset_cause: crate::auto_aspect::AutoAspectResetCause::Reload,
                    viewer_adoption: super::ViewerOpenAdoption::ContextContinuation,
                    first_display_action: FirstDisplayAction::None,
                    navigation_after_hydration: None,
                    audio_art_prune: None,
                    auto_aspect_seed: None,
                    source_path: folder.clone(),
                    source_is_directory: true,
                    prepared_subfolder: None,
                    prepared_page_edits: None,
                    prepared_aggregate: None,
                    catalog_existing_keys: HashSet::new(),
                    video_items: Vec::new(),
                    sli_seq: 0,
                    sli_t0: started_at,
                    items_len: self.items.len(),
                    detached_physical: true,
                    tx,
                    cancel: Arc::new(AtomicBool::new(false)),
                    restore_started_at: started_at,

                    restore_intent: crate::app::StartupListIntent::PreservePresentation,
                }),
                deferred_fullscreen: None,
                favorite_failures: Vec::new(),
                warning: None,
                source_change_reprobe: false,
                book_restore: None,
                clear_sidecar_cache_after_flush: false,
                effects: RestoreEffects::default(),
            },
            phase: Phase::Resuming,
        }));
        rx
    }

    /// Main-list DirectMedia hydration uses PageContinuation rather than the
    /// detached PreservePresentation fixture. Keep that setup inside its owner.
    #[cfg(all(test, windows))]
    pub(in crate::app) fn activate_live_main_sidecar_restore_for_test(
        &mut self,
        folder: PathBuf,
    ) -> Receiver<ThumbMsg> {
        let receiver = self.activate_live_sidecar_restore_for_test(folder);
        let ContinuationOwner::Live(continuation) =
            &mut self.sidecar_restore.as_mut().unwrap().common.continuation
        else {
            unreachable!("live hydration fixture")
        };
        continuation.detached_physical = false;
        continuation.restore_intent = crate::app::StartupListIntent::PageContinuation;
        receiver
    }

    #[cfg(test)]
    pub(super) fn with_sidecar_collection_owner_for_test<R>(
        &mut self,
        f: impl FnOnce(&mut super::collection_navigation::PreparedCollectionPhysicalNavigation) -> R,
    ) -> R {
        let ContinuationOwner::Live(continuation) =
            &mut self.sidecar_restore.as_mut().unwrap().common.continuation
        else {
            panic!("live collection hydration required");
        };
        assert!(matches!(
            continuation.first_display_action,
            FirstDisplayAction::Zip { .. }
        ));
        let Some(super::MainListAfterHydration::CollectionNavigation { owner, .. }) =
            &mut continuation.navigation_after_hydration
        else {
            panic!("collection navigation must own hydration");
        };
        f(owner)
    }

    #[cfg(test)]
    pub(super) fn set_live_sidecar_first_display_for_test(
        &mut self,
        first_display: FirstDisplayAction,
        navigation: Option<MainListAfterHydration>,
    ) {
        let ContinuationOwner::Live(continuation) =
            &mut self.sidecar_restore.as_mut().unwrap().common.continuation
        else {
            panic!("test requires a live hydration continuation");
        };
        continuation.first_display_action = first_display;
        continuation.navigation_after_hydration = navigation;
    }

    /// Discard semantic input while keeping release edges available to the
    /// existing hold owners. Nothing retained here is queued for replay after
    /// the restore terminal.
    pub(crate) fn consume_input_during_sidecar_restore(&mut self, ctx: &egui::Context) {
        if !self.sidecar_restore_blocks_projected_context() {
            return;
        }
        Self::sanitize_sidecar_restore_viewport_input(
            ctx,
            ctx.viewport_id() != egui::ViewportId::ROOT
                && !self.sidecar_restore_root_lifecycle_close_requested(),
        );
        self.finish_sidecar_restore_context_gestures(ctx);
    }

    fn finish_sidecar_restore_context_gestures(&mut self, ctx: &egui::Context) {
        // These owners were derived before the modal began, so filtering RawInput alone cannot
        // release them.  End the gestures explicitly on every mounted-context pass; none of the
        // transient pointer deltas is replayed after restore.
        self.compare_view_mode.cancel_wipe_drag();
        self.fs_middle_zoom_drag = None;
        self.mouse_middle_click_start = None;
        self.analysis_guide_drag = None;
        self.pending_native_drag = None;
        self.fs_seek_drag_active = false;
        self.fs_seek_gesture = crate::ui_fullscreen::StillSeekGesture::Idle;
        self.fullscreen_navigator_interaction
            .end_pointer_gesture_for_park();
        self.capture_region_selection = None;
        self.fs_secondary_press.cancel();
        self.finish_gamepad_input_for_sidecar_restore(ctx);
    }

    pub(super) fn begin_root_input_gate_pass(&mut self, ctx: &egui::Context) {
        if ctx.viewport_id() == egui::ViewportId::ROOT {
            self.root_input_gate = RootInputGate::Before {
                pass: RootInputGatePass(ctx.cumulative_pass_nr()),
                sanitize: None,
            };
        }
    }

    pub(super) fn end_root_input_gate_pass(&mut self) {
        self.root_input_gate = RootInputGate::OutsidePass;
    }

    /// Called only by the three restore-start boundaries. Capture the predicate
    /// and CancelClose policy now, while the initiating context is still mounted.
    pub(super) fn sanitize_input_for_started_sidecar_restore(&mut self, ctx: &egui::Context) {
        if !self.sidecar_restore_blocks_projected_context() {
            return;
        }
        let cancel_close = ctx.viewport_id() != egui::ViewportId::ROOT
            && !self.sidecar_restore_root_lifecycle_close_requested();
        let pass = RootInputGatePass(ctx.cumulative_pass_nr());
        if ctx.viewport_id() == egui::ViewportId::ROOT
            && let RootInputGate::Before {
                pass: gate_pass,
                sanitize,
            } = &mut self.root_input_gate
            && *gate_pass == pass
        {
            if sanitize.is_none() {
                *sanitize = Some(StartedSidecarViewportInput { pass, cancel_close });
                Self::log_started_sidecar_input_gate("deferred", pass);
            }
        } else {
            Self::sanitize_sidecar_restore_viewport_input(ctx, cancel_close);
        }
        self.finish_sidecar_restore_context_gestures(ctx);
    }

    /// Run after the tree has read the untouched event/witness pair. The normal
    /// consumer still evaluates this pass' mounted context. A start request only
    /// carries viewport work, so it remains valid after a context mount changes.
    pub(super) fn consume_sidecar_restore_input_at_root_gate(&mut self, ctx: &egui::Context) {
        let request = if ctx.viewport_id() == egui::ViewportId::ROOT {
            let pass = RootInputGatePass(ctx.cumulative_pass_nr());
            match std::mem::replace(&mut self.root_input_gate, RootInputGate::Passed(pass)) {
                RootInputGate::Before { sanitize, .. } => {
                    sanitize.filter(|request| request.pass == pass)
                }
                RootInputGate::Passed(previous) if previous == pass => None,
                RootInputGate::OutsidePass | RootInputGate::Passed(_) => None,
            }
        } else {
            None
        };
        self.consume_input_during_sidecar_restore(ctx);
        if let Some(request) = request {
            Self::sanitize_sidecar_restore_viewport_input(ctx, request.cancel_close);
            Self::log_started_sidecar_input_gate("applied", request.pass);
        }
    }

    fn log_started_sidecar_input_gate(action: &'static str, pass: RootInputGatePass) {
        crate::logger::log(format!(
            "sidecar restore viewport input {action}: root_pass={}",
            pass.0
        ));
        if crate::perf::is_enabled() {
            crate::perf::event(
                "sidecar_restore",
                "root_input_gate",
                None,
                0,
                &[
                    ("action", serde_json::json!(action)),
                    ("pass", serde_json::json!(pass.0)),
                ],
            );
        }
    }

    /// Sanitize one egui viewport before any of its direct input consumers run.
    ///
    /// `egui::Modal` captures widgets after it is drawn, but child viewports own independent
    /// input state and the top modal layer initially reflects the previous pass.  Raw event
    /// filtering therefore is insufficient: scroll and pointer button state have already been
    /// derived by egui.  Reset those derived values at the viewport boundary as well.
    pub(crate) fn consume_sidecar_restore_viewport_input(ctx: &egui::Context) {
        Self::sanitize_sidecar_restore_viewport_input(
            ctx,
            ctx.viewport_id() != egui::ViewportId::ROOT,
        );
    }

    fn sanitize_sidecar_restore_viewport_input(ctx: &egui::Context, cancel_close: bool) {
        if cancel_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        ctx.input_mut(|input| {
            input.events.retain(sidecar_restore_retains_egui_event);
            input.smooth_scroll_delta = egui::Vec2::ZERO;
            input.pointer = egui::PointerState::default();
            input.keys_down.clear();
        });
        ctx.stop_dragging();
    }

    /// User close is part of the modal's semantic-input block. Tray/installer shutdown is an
    /// unavoidable process lifecycle request and must retain the existing shutdown path.
    pub(crate) fn sidecar_restore_root_lifecycle_close_requested(&self) -> bool {
        self.tray_controller
            .as_ref()
            .is_some_and(|controller| controller.is_quit_requested())
            || self.shutdown_requested.load(Ordering::SeqCst)
    }

    /// Resolve App-owned recovery state before the existing process-exit persistence boundary.
    ///
    /// During `Checking`, the worker owns immutable snapshots while their live cache owners
    /// remain in `self.sidecars`. Join this worker and reconcile its exact reservations before
    /// the existing exit flush; otherwise a disconnected writer can make both the worker and
    /// exit fallback write the same fixed temporary path concurrently. A cache owner mutated
    /// after capture keeps its newer dirty state for the established exit writer contract.
    pub(crate) fn resolve_sidecar_restore_for_exit(&mut self) {
        let Some(mut state) = self.sidecar_restore.take() else {
            return;
        };
        state.common.continuation.discard();
        if let Phase::Checking(mut checking) = state.phase {
            let join_result = checking
                .handle
                .take()
                .expect("checking owns its worker handle")
                .join()
                .map_err(|_| "sidecar restore checking worker panicked during exit".to_string());
            let worker_result = join_result.and_then(|()| match checking.terminal.take() {
                Some(result) => result,
                None => checking.rx.try_recv().map_err(|error| {
                    format!("sidecar restore checking result unavailable: {error}")
                }),
            });
            let reservations = checking
                .reservations
                .take()
                .expect("checking owns flush reservations");
            let flush_result = match worker_result {
                Ok(worker) => {
                    self.retire_sidecar_probe_proofs(worker.proof_candidate);
                    worker.flush
                }
                Err(error) => Err(error),
            };
            if let Err(error) =
                reservations.resolve_in_place(&mut self.sidecars, flush_result, false)
            {
                crate::logger::log(format!(
                    "sidecar restore exit flush reconciliation failed: {error}"
                ));
            }
        }
        for command in std::mem::take(&mut state.common.favorite_failures) {
            self.restore_failed_favorite_command(command);
        }
        crate::logger::log(format!(
            "sidecar restore cancelled for process exit request={}",
            state.common.request_id
        ));
    }

    #[cfg(test)]
    pub(crate) fn defer_sidecar_restore_fullscreen(
        &mut self,
        idx: usize,
        trigger: HistoryTrigger,
        requested_materialization: FsOpenMaterialization,
        load_contract: FsPageLoadContract,
    ) -> bool {
        self.defer_sidecar_restore_fullscreen_with_metadata_boundary(
            idx,
            trigger,
            requested_materialization,
            load_contract,
            FsMetadataBoundary::Manual,
        )
    }

    /// The continuation retains the policy of the accepted open, including across hydration.
    #[cfg(test)]
    pub(super) fn defer_sidecar_restore_fullscreen_with_metadata_boundary(
        &mut self,
        idx: usize,
        trigger: HistoryTrigger,
        requested_materialization: FsOpenMaterialization,
        load_contract: FsPageLoadContract,
        metadata_boundary: FsMetadataBoundary,
    ) -> bool {
        self.defer_sidecar_restore_fullscreen_with_notice(
            idx,
            trigger,
            requested_materialization,
            load_contract,
            metadata_boundary,
            None,
        )
    }

    #[cfg(test)]
    pub(super) fn defer_sidecar_restore_fullscreen_with_notice(
        &mut self,
        idx: usize,
        trigger: HistoryTrigger,
        requested_materialization: FsOpenMaterialization,
        load_contract: FsPageLoadContract,
        metadata_boundary: FsMetadataBoundary,
        resume_notice: Option<BookResumeNotice>,
    ) -> bool {
        self.defer_sidecar_restore_fullscreen_with_adoption(
            idx,
            trigger,
            requested_materialization,
            load_contract,
            metadata_boundary,
            resume_notice,
            super::ViewerOpenAdoption::ContextContinuation,
        )
    }

    #[cfg(test)]
    pub(super) fn defer_sidecar_restore_fullscreen_with_adoption(
        &mut self,
        idx: usize,
        trigger: HistoryTrigger,
        requested_materialization: FsOpenMaterialization,
        load_contract: FsPageLoadContract,
        metadata_boundary: FsMetadataBoundary,
        resume_notice: Option<BookResumeNotice>,
        viewer_adoption: super::ViewerOpenAdoption,
    ) -> bool {
        self.defer_sidecar_restore_fullscreen_with_adoption_and_landing(
            idx,
            trigger,
            requested_materialization,
            load_contract,
            metadata_boundary,
            resume_notice,
            viewer_adoption,
            None,
        )
    }

    #[cfg(test)]
    pub(super) fn defer_sidecar_restore_fullscreen_with_adoption_and_landing(
        &mut self,
        idx: usize,
        trigger: HistoryTrigger,
        requested_materialization: FsOpenMaterialization,
        load_contract: FsPageLoadContract,
        metadata_boundary: FsMetadataBoundary,
        resume_notice: Option<BookResumeNotice>,
        viewer_adoption: super::ViewerOpenAdoption,
        landing: Option<crate::ui_fullscreen::FsPageLanding>,
    ) -> bool {
        self.defer_sidecar_restore_fullscreen_with_admission(
            idx,
            trigger,
            requested_materialization,
            load_contract,
            metadata_boundary,
            resume_notice,
            viewer_adoption,
            landing,
        )
        .handled
    }

    pub(super) fn defer_sidecar_restore_fullscreen_with_admission(
        &mut self,
        idx: usize,
        trigger: HistoryTrigger,
        requested_materialization: FsOpenMaterialization,
        load_contract: FsPageLoadContract,
        metadata_boundary: FsMetadataBoundary,
        resume_notice: Option<BookResumeNotice>,
        viewer_adoption: super::ViewerOpenAdoption,
        landing: Option<crate::ui_fullscreen::FsPageLanding>,
    ) -> super::ActionRouteResult {
        if self.sidecar_restore.is_none() {
            return super::ActionRouteResult::new(false, super::ActionAdmission::Rejected);
        }
        let context = self.sidecar_restore_projected_context();
        let generation = self.items_generation;
        let slideshow_purpose = self.qualified_slideshow_round_for_target(idx).map(|round| {
            super::book_composition_permission::BookTargetPurpose::FirstInBook(Some(round))
        });
        let accepted = if let Some(item_key) = self.items.get(idx).map(GridItem::perf_key) {
            if let Some(state) = self.sidecar_restore.as_mut() {
                state.defer_fullscreen_with_landing(
                    context,
                    generation,
                    idx,
                    trigger,
                    item_key,
                    requested_materialization,
                    load_contract,
                    metadata_boundary,
                    resume_notice,
                    viewer_adoption,
                    landing,
                )
            } else {
                false
            }
        } else {
            false
        };
        if accepted
            && let Some(deferred) = self
                .sidecar_restore
                .as_mut()
                .and_then(|state| state.common.deferred_fullscreen.as_mut())
        {
            deferred.slideshow_purpose = slideshow_purpose;
        }
        if accepted
            && metadata_boundary == FsMetadataBoundary::RatingMembership
            && self.sidecar_restore_rating_deferred_target() == Some(idx)
        {
            if let ContinuationOwner::Live(continuation) =
                &mut self.sidecar_restore.as_mut().unwrap().common.continuation
            {
                // Acceptance consumes the older demand now. Cancelling this Rating target
                // later must not revive first-display navigation at hydration completion.
                if matches!(
                    continuation.first_display_action,
                    FirstDisplayAction::AutoFullscreenFolder | FirstDisplayAction::ArchiveBook(_)
                ) {
                    continuation.first_display_action = FirstDisplayAction::None;
                }
                if matches!(
                    continuation.navigation_after_hydration,
                    Some(MainListAfterHydration::RequiredFullscreen { .. })
                ) {
                    continuation.navigation_after_hydration = None;
                }
                if matches!(
                    continuation.first_display_action,
                    FirstDisplayAction::Zip { .. }
                        | FirstDisplayAction::Pdf { .. }
                        | FirstDisplayAction::WarmPdf
                ) {
                    // The exact current source/generation owns this bundled reopen. Keep
                    // the ZIP/PDF maintenance tail, but consume its superseded page choice.
                    self.fs_nav_after_pdf_enumerate = None;
                }
            }
        }
        // Active means every fullscreen mutation is consumed. Only an exact target request is
        // retained above; an invalid/sibling request must not fall through to raw/final/video work.
        super::ActionRouteResult::new(true, super::ActionAdmission::from_accepted(accepted))
    }

    /// A chosen Rating landing is the reader endpoint while its exact owner prepares it.
    pub(super) fn sidecar_restore_rating_deferred_target(&self) -> Option<usize> {
        let state = self.sidecar_restore.as_ref()?;
        if !self.sidecar_restore_context_current(&state.common) {
            return None;
        }
        let deferred = state.common.deferred_fullscreen.as_ref()?;
        (deferred.metadata_boundary == FsMetadataBoundary::RatingMembership
            && deferred.matches_item(&self.items))
        .then_some(deferred.idx)
    }

    pub(super) fn cancel_sidecar_restore_rating_deferred_target(&mut self) {
        if self.sidecar_restore_rating_deferred_target().is_some() {
            self.sidecar_restore
                .as_mut()
                .unwrap()
                .common
                .deferred_fullscreen = None;
        }
    }

    #[cfg(windows)]
    fn sidecar_restore_projected_context(&self) -> ViewerContextId {
        self.projected_viewer_context_id()
    }

    #[cfg(not(windows))]
    fn sidecar_restore_projected_context(&self) -> ViewerContextId {
        ViewerContextId::single_context()
    }

    fn sidecar_restore_eligible(&self, source_path: &Path, has_prepared_aggregate: bool) -> bool {
        !has_prepared_aggregate
            && !is_synthetic_view_path(source_path)
            && (self.settings.sidecar_backup_enabled || self.settings.tag_sidecar_backup_enabled)
    }

    fn sidecar_restore_folder(source_path: &Path, source_is_directory: bool) -> PathBuf {
        if !source_is_directory {
            source_path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| source_path.to_path_buf())
        } else {
            source_path.to_path_buf()
        }
    }

    /// The accepted display cannot resume before its logical index exists. Rare worker
    /// creation failures use the same cancel/notify/reload contract as disconnection.
    pub(super) fn cancel_unprepared_sidecar_display(
        &mut self,
        continuation: SidecarLoadContinuation,
    ) {
        continuation.cancel.store(true, Ordering::Relaxed);
        crate::logger::log(
            "reading position preparation unavailable; display continuation cancelled",
        );
        self.show_feedback_warning(
            "読書位置を準備できませんでした。一覧を再読み込みしてください".into(),
        );
        if self
            .current_folder
            .as_deref()
            .is_some_and(|source| crate::folder_tree::path_eq(source, &continuation.source_path))
        {
            if self
                .pdf_enumerate_pending
                .as_deref()
                .is_some_and(|pending| {
                    crate::folder_tree::path_eq(&pending.0, &continuation.source_path)
                })
            {
                self.pdf_enumerate_pending = None;
            }
            if self.zip_enumerate_pending.as_ref().is_some_and(|pending| {
                crate::folder_tree::path_eq(&pending.zip_path, &continuation.source_path)
            }) {
                self.zip_enumerate_pending = None;
            }
            self.fs_nav_after_pdf_enumerate = None;
            self.finish_visible_container_fs_nav_failed();
            #[cfg(windows)]
            self.terminate_active_detached_open_before_viewport("page_index_worker_unavailable");
        }
    }

    /// One App-global identity source for live hydration and index-only requests.
    /// Cancelling a request or mounting another viewer never rewinds this sequence.
    fn next_sidecar_restore_request_id(&mut self) -> u64 {
        self.sidecar_restore_request_seq = self
            .sidecar_restore_request_seq
            .checked_add(1)
            .expect("sidecar restore request sequence exhausted");
        self.sidecar_restore_request_seq
    }

    pub(super) fn begin_sidecar_restore(
        &mut self,
        continuation: SidecarLoadContinuation,
        has_prepared_aggregate: bool,
    ) -> Result<(), SidecarLoadContinuation> {
        self.begin_sidecar_restore_with_search_index(continuation, has_prepared_aggregate, None)
    }

    pub(super) fn publish_prepared_search_page_identity_index(
        &mut self,
        index: Arc<super::file_type_resume::PreparedPageIdentityIndex>,
    ) {
        let previous = std::mem::replace(&mut self.page_identity_index, index);
        self.retire_smart_folder_payloads([
            Box::new(previous) as smart_folder::RetiredSmartFolderPayload
        ]);
    }

    pub(super) fn begin_sidecar_restore_with_search_index(
        &mut self,
        continuation: SidecarLoadContinuation,
        has_prepared_aggregate: bool,
        prepared_search_index: Option<Arc<super::file_type_resume::PreparedPageIdentityIndex>>,
    ) -> Result<(), SidecarLoadContinuation> {
        let restore_sidecar = self
            .sidecar_restore_eligible(&continuation.source_path, has_prepared_aggregate)
            && continuation.restore_intent.imports_sidecars();
        #[cfg(test)]
        if restore_sidecar {
            IMPORT_STARTS.with(|calls| calls.set(calls.get() + 1));
        }
        if self.sidecar_restore.is_some() {
            crate::logger::log(
                "sidecar restore request rejected: another restore already owns the App"
                    .to_string(),
            );
            return Err(continuation);
        }

        // Only matching, fully prepared Ctrl+S / Ctrl+T result adoptions
        // supply an index. Physical hydration and every other projection keep
        // their existing owner, admission and sidecar gates.
        if let Some(index) = prepared_search_index
            && !restore_sidecar
            && self.archive_source_override.is_none()
            && matches!(
                self.projection_recipe,
                super::book_materialization::ProjectionRecipe::ExtractedResult(
                    super::book_materialization::ExtractedSurface::Search(
                        super::top_level_grid_view::TopLevelSearchView::Favorite
                            | super::top_level_grid_view::TopLevelSearchView::Tag
                    )
                )
            )
            && matches!(
                super::file_type_resume::LegacyResumeSource::from_recipe(&self.projection_recipe),
                super::file_type_resume::LegacyResumeSource::General
            )
        {
            self.publish_prepared_search_page_identity_index(index);
            // Keep the normal owner's non-book initialization (including shift
            // availability). Search results have no book scope, so this admits no read.
            let request_id = self.next_sidecar_restore_request_id();
            let book_restore = self.begin_book_shift_restore(request_id);
            debug_assert!(book_restore.is_none());
            self.resume_loading_items_after_sidecar(
                continuation,
                &SidecarModalObservation::default(),
                None,
            );
            self.spread_shift.finish_fenced_book_resume();
            return Ok(());
        }

        // An empty non-import list has no identities or provenance to discover.
        // Publish its policy immediately and use the existing display tail, so a
        // loading shell remains navigable while its list producer is still running.
        if self.items.is_empty() && !restore_sidecar {
            let previous = std::mem::replace(
                &mut self.page_identity_index,
                Arc::new(super::file_type_resume::PreparedPageIdentityIndex::empty(
                    self.settings.file_type_visibility.clone(),
                )),
            );
            self.retire_smart_folder_payloads([
                Box::new(previous) as smart_folder::RetiredSmartFolderPayload
            ]);
            self.resume_loading_items_after_sidecar(
                continuation,
                &SidecarModalObservation::default(),
                None,
            );
            return Ok(());
        }

        // The same accepted-list hydration owner prepares resume identities even when
        // sidecar backup is disabled. A separate pending owner would allow first display
        // or fullscreen to race the projection, so retain the existing input/continuation gate.
        let items = self.items.clone();
        let logical = self.archive_source_override.clone();
        let policy = self.settings.file_type_visibility.clone();
        let resume_source =
            super::file_type_resume::LegacyResumeSource::from_recipe(&self.projection_recipe);
        let (page_index_tx, page_index_rx) = mpsc::channel();
        if let Err(error) = std::thread::Builder::new()
            .name("reading-position-prepare".to_owned())
            .spawn(move || {
                let prepared =
                    super::file_type_resume::PreparedPageIdentityIndex::prepare_for_source(
                        &items,
                        logical.as_deref(),
                        policy,
                        resume_source,
                    );
                let _ = page_index_tx.send(prepared);
            })
        {
            crate::logger::log(format!(
                "reading position preparation worker failed: {error}"
            ));
            return Err(continuation);
        }
        let target_context = self.sidecar_restore_projected_context();
        let items_generation = self.items_generation;
        let folder = Self::sidecar_restore_folder(
            &continuation.source_path,
            continuation.source_is_directory,
        );
        let families = crate::sidecar_import::ImportFamilies {
            edits: self.settings.sidecar_backup_enabled,
            tags: self.settings.tag_sidecar_backup_enabled,
        };
        let mut tag_item_keys = self
            .items
            .iter()
            .filter_map(tag_item_path)
            .map(crate::tags_db::item_key_for_path)
            .collect::<Vec<_>>();
        tag_item_keys.sort();
        tag_item_keys.dedup();
        let data_dir = crate::data_dir::get();
        let source_path = continuation.source_path.clone();
        let clear_sidecar_cache_after_flush = !continuation.detached_physical;

        let request_id = self.next_sidecar_restore_request_id();
        let started_at = continuation.restore_started_at;
        let book_restore = self.begin_book_shift_restore(request_id);
        self.sidecar_restore = Some(Box::new(SidecarRestoreState {
            #[cfg(test)]
            checking_relay: None,
            common: Common {
                modal_observation: SidecarModalObservation::default(),
                request_id,
                started_at,
                target_context,
                items_generation,
                folder,
                data_dir,
                families,
                tag_item_keys,
                source_path: Some(source_path),
                continuation: ContinuationOwner::Live(continuation),
                deferred_fullscreen: None,
                favorite_failures: Vec::new(),
                warning: None,
                source_change_reprobe: false,
                book_restore,
                clear_sidecar_cache_after_flush,
                effects: RestoreEffects::default(),
            },
            // Keep every cache owner in the App throughout recovery. Checking only borrows
            // immutable Arc snapshots after accepted DB completions and their sidecar mirrors
            // have crossed the quiescence barriers.
            phase: Phase::PreparingPageIndex(PreparingPageIndex {
                rx: page_index_rx,
                next: if restore_sidecar {
                    PageIndexContinuation::RestoreSidecar
                } else {
                    PageIndexContinuation::ResumeDisplay
                },
            }),
        }));
        #[cfg(windows)]
        {
            let discarded = self.activation_open_path_rx.try_iter().count();
            if discarded > 0 {
                crate::logger::log(format!(
                    "sidecar restore discarded {discarded} queued activation open request(s)"
                ));
            }
        }
        crate::logger::log(format!(
            "sidecar restore started request={request_id} context={target_context:?} generation={items_generation} folder={}",
            self.sidecar_restore
                .as_ref()
                .unwrap()
                .common
                .folder
                .display()
        ));
        // Before the root gate, only viewport input waits for tree recognition.
        // Context gestures end immediately; after the gate, sanitize this pass now.
        if let Some(ctx) = self.edit_preview_repaint_ctx.clone() {
            self.sanitize_input_for_started_sidecar_restore(&ctx);
        }
        Ok(())
    }

    /// A fixed snapshot changes the item index space after its parent has already
    /// hydrated. Reuse the hydration owner solely for the new immutable page map;
    /// no sidecar import, metadata prewarm or first-display action runs again.
    pub(super) fn prepare_snapshot_page_identity_index(
        &mut self,
        policy: crate::file_type_visibility::FileTypeVisibility,
    ) {
        self.prepare_listing_page_identity_index(
            policy,
            self.archive_source_override.clone(),
            PageIndexPublication::SnapshotListView,
        );
    }

    pub(super) fn attach_archive_book_index_continuation(
        &mut self,
        deferred: DeferredFsReopen,
    ) -> bool {
        let Some(state) = self.sidecar_restore.as_ref() else {
            return false;
        };
        if !self.sidecar_restore_context_current(&state.common) {
            return false;
        }
        // A/a share a composition scope, but are distinct resume books. A new
        // book-open request always owns a fresh FIFO read, even in that case.
        let restore = state
            .common
            .book_restore
            .is_none()
            .then(|| state.common.request_id);
        let restore = restore.and_then(|request_id| self.begin_book_shift_restore(request_id));
        let state = self.sidecar_restore.as_mut().unwrap();
        if restore.is_some() {
            state.common.book_restore = restore;
        }
        if let ContinuationOwner::IndexOnly {
            after_prepare,
            cancel,
        } = &mut state.common.continuation
        {
            if !cancel.load(Ordering::Relaxed) {
                *after_prepare = IndexOnlyAfterPrepare::OpenArchiveBook(deferred);
                return true;
            }
        }
        false
    }

    pub(crate) fn prepare_current_listing_page_identity_index(
        &mut self,
        policy: crate::file_type_visibility::FileTypeVisibility,
        logical_override: Option<PathBuf>,
    ) {
        self.prepare_listing_page_identity_index(
            policy,
            logical_override,
            PageIndexPublication::CurrentListing,
        );
    }

    fn prepare_listing_page_identity_index(
        &mut self,
        policy: crate::file_type_visibility::FileTypeVisibility,
        logical_override: Option<PathBuf>,
        publication: PageIndexPublication,
    ) {
        let superseded = self.sidecar_restore.as_ref().is_some_and(|state| {
            state.common.target_context == self.sidecar_restore_projected_context()
                && matches!(
                    state.common.continuation,
                    ContinuationOwner::IndexOnly { .. }
                )
                && !self.sidecar_restore_context_current(&state.common)
        });
        if superseded {
            let mut previous = self.sidecar_restore.take().expect("checked index owner");
            #[cfg(windows)]
            let had_deferred_fullscreen = previous.common.deferred_fullscreen.is_some();
            previous.common.discard_target();
            #[cfg(windows)]
            if had_deferred_fullscreen {
                self.terminate_active_detached_open_before_viewport("page_index_superseded");
            }
            // No imports or mutable sidecar reservations exist in an IndexOnly owner.
            // The worker drops an unreceived map on its own thread.
        }
        if self.sidecar_restore.is_some() {
            crate::logger::log("snapshot page index preparation rejected: hydration owner is busy");
            self.show_feedback_warning("一覧の準備が完了してから固定してください".into());
            return;
        }
        let source_path = self.current_folder.clone();
        let items = self.items.clone();
        let logical = logical_override;
        let resume_source =
            super::file_type_resume::LegacyResumeSource::from_recipe(&self.projection_recipe);
        let (tx, rx) = mpsc::channel();
        let previous = std::mem::replace(
            &mut self.page_identity_index,
            Arc::new(super::file_type_resume::PreparedPageIdentityIndex::empty(
                policy.clone(),
            )),
        );
        self.retire_smart_folder_payloads([
            Box::new(previous) as smart_folder::RetiredSmartFolderPayload
        ]);
        if let Err(error) = std::thread::Builder::new()
            .name("snapshot-reading-position-prepare".into())
            .spawn(move || {
                let index = super::file_type_resume::PreparedPageIdentityIndex::prepare_for_source(
                    &items,
                    logical.as_deref(),
                    policy,
                    resume_source,
                );
                let _ = tx.send(index);
            })
        {
            crate::logger::log(format!("snapshot reading position worker failed: {error}"));
            // Its disconnected receiver remains owned by the preparation gate. The
            // ordinary poll cancels any deferred open through the same failure tail.
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let request_id = self.next_sidecar_restore_request_id();
        let book_restore = if self.spread_shift.scope != self.current_spread_shift_scope() {
            self.begin_book_shift_restore(request_id)
        } else {
            None
        };
        self.sidecar_restore = Some(Box::new(SidecarRestoreState {
            #[cfg(test)]
            checking_relay: None,
            common: Common {
                modal_observation: SidecarModalObservation::default(),
                request_id,
                started_at: std::time::Instant::now(),
                target_context: self.sidecar_restore_projected_context(),
                items_generation: self.items_generation,
                folder: source_path.clone().unwrap_or_default(),
                data_dir: crate::data_dir::get(),
                families: crate::sidecar_import::ImportFamilies {
                    edits: false,
                    tags: false,
                },
                tag_item_keys: Vec::new(),
                source_path,
                continuation: ContinuationOwner::IndexOnly {
                    cancel,
                    after_prepare: IndexOnlyAfterPrepare::None,
                },
                deferred_fullscreen: None,
                favorite_failures: Vec::new(),
                warning: None,
                source_change_reprobe: false,
                book_restore,
                clear_sidecar_cache_after_flush: false,
                effects: RestoreEffects::default(),
            },
            phase: Phase::PreparingPageIndex(PreparingPageIndex {
                rx,
                next: PageIndexContinuation::PrepareOnly(publication),
            }),
        }));
        if let Some(ctx) = self.edit_preview_repaint_ctx.clone() {
            self.sanitize_input_for_started_sidecar_restore(&ctx);
            ctx.request_repaint();
        }
    }

    fn report_sidecar_restore_flush_failure(&mut self, error: String) {
        crate::logger::log(format!("sidecar restore flush failed: {error}"));
        self.show_feedback_warning(format!("サイドカーの保存を完了できませんでした: {error}"));
    }

    fn sidecar_restore_context_current(&self, common: &Common) -> bool {
        self.sidecar_restore_projected_context() == common.target_context
            && self.items_generation == common.items_generation
            && match (
                self.current_folder.as_deref(),
                common.source_path.as_deref(),
            ) {
                (Some(current), Some(captured)) => crate::folder_tree::path_eq(current, captured),
                (None, None) => true,
                _ => false,
            }
    }

    fn sidecar_restore_explicit_selection(&self, common: &Common) -> Option<usize> {
        let deferred = common.deferred_fullscreen.as_ref()?;
        (self.sidecar_restore_context_current(common)
            && deferred.viewer_adoption.owns_file_selection()
            && deferred.matches_item(&self.items))
        .then_some(deferred.idx)
    }

    fn sidecar_restore_has_conflicting_work(
        &mut self,
        release_tag_db_for_import: bool,
    ) -> Result<bool, String> {
        let transfer_busy =
            self.metadata_transfer_writers_busy_for_sidecar_restore(release_tag_db_for_import)?;
        Ok(transfer_busy
            || self.edit_bundle_paste_pending.is_some()
            || self.edit_bundle_apply_pending.is_some()
            || self.edit_bundle_bulk_pending.is_some()
            || self.content_identity_restore_pending.is_some()
            || self.metadata_transfer_active_for_sidecar_restore())
    }

    fn sidecar_restore_start_checking(&mut self, state: &mut SidecarRestoreState) -> Phase {
        let (reservations, batch) =
            crate::sidecar::prepare_worker_flush_in_place(self.sidecars.values());
        let (tx, rx) = mpsc::channel();
        let folder = state.common.folder.clone();
        let data_dir = state.common.data_dir.clone();
        let families = state.common.families;
        let cancel = Arc::clone(state.common.continuation.cancel());
        let prior = self.sidecar_probe_reuse.candidate(&folder);
        let allow_new_proof = self.smart_folder_retired_payloads.is_empty();
        let spawned = std::thread::Builder::new()
            .name("sidecar-restore-recheck".to_owned())
            .spawn(move || {
                let flush = batch.run_on_worker(SIDECAR_WRITER_IDLE_TIMEOUT);
                let checked = flush.as_ref().ok().map(|_| {
                    crate::sidecar_import::probe_for_restore(
                        &folder,
                        &data_dir,
                        families,
                        &cancel,
                        prior.as_ref(),
                        allow_new_proof,
                    )
                });
                let (probe, proof_candidate, reuse) = match checked {
                    Some(checked) => (Some(checked.probe), checked.proof_candidate, checked.reuse),
                    None => (
                        None,
                        None,
                        crate::sidecar_import::SidecarProbeReuseOutcome::Miss(
                            crate::sidecar_import::SidecarProbeReuseMissReason::Ineligible,
                        ),
                    ),
                };
                let _ = tx.send(CheckingWorkerResult {
                    flush,
                    probe,
                    proof_candidate,
                    reuse,
                });
            });
        match spawned {
            Err(error) => {
                state.common.warning =
                    Some(format!("復元前の保存確認を開始できませんでした: {error}"));
                Phase::Resuming
            }
            Ok(handle) => Phase::Checking(Checking {
                reservations: Some(reservations),
                rx,
                handle: Some(handle),
                terminal: None,
            }),
        }
    }

    fn sidecar_restore_start_running(
        &mut self,
        state: &mut SidecarRestoreState,
        action: RequiredAction,
    ) -> Phase {
        if matches!(action, RequiredAction::Import { edits: true })
            && self.edit_preview_cache.is_none()
        {
            append_warning(
                &mut state.common.warning,
                "編集プレビューDBを開けないため、サイドカー復元を開始しませんでした".to_string(),
            );
            return self.sidecar_restore_start_cache_refresh(state);
        }
        let invalidator = self
            .edit_preview_cache
            .as_ref()
            .map(|cache| cache.invalidator());
        let (tx, rx) = mpsc::channel();
        let folder = state.common.folder.clone();
        let data_dir = state.common.data_dir.clone();
        let families = state.common.families;
        let cancel = Arc::clone(state.common.continuation.cancel());
        let spawned = std::thread::Builder::new()
            .name("sidecar-restore-commit".to_owned())
            .spawn(move || {
                let result = match action {
                    RequiredAction::Import { .. } => {
                        match crate::sidecar::SidecarFile::load_for_import(&folder) {
                            crate::sidecar::SidecarImportLoad::Loaded(loaded) => {
                                RunningWorkerResult::Import(
                                    crate::sidecar_import::prepare(loaded, families, &cancel).map(
                                        |prepared| {
                                            crate::sidecar_import::commit(
                                                &data_dir, prepared, &cancel,
                                            )
                                        },
                                    ),
                                )
                            }
                            _ => RunningWorkerResult::SourceChanged(
                                "sidecar source changed before the import worker loaded it"
                                    .to_string(),
                            ),
                        }
                    }
                    RequiredAction::ClearMissingMarkers => RunningWorkerResult::MarkerClear(
                        crate::sidecar_import::clear_missing_markers(
                            &folder, &data_dir, families, &cancel,
                        ),
                    ),
                    RequiredAction::Resume
                    | RequiredAction::Reprobe
                    | RequiredAction::RefreshCache => {
                        unreachable!("non-commit actions never start a commit worker")
                    }
                };
                let result = invalidate_imported_previews(result, invalidator.as_ref());
                let _ = tx.send(result);
            });
        if let Err(error) = spawned {
            state.common.warning = Some(format!(
                "サイドカー復元workerを開始できませんでした: {error}"
            ));
            self.sidecar_restore_start_cache_refresh(state)
        } else {
            Phase::Running(Running { rx })
        }
    }

    fn sidecar_restore_start_cache_refresh(&mut self, state: &mut SidecarRestoreState) -> Phase {
        self.sidecar_restore_start_cache_refresh_with_mode(state, CacheRefreshMode::SidecarOnly)
    }

    fn sidecar_restore_start_unknown_commit_recovery(
        &mut self,
        state: &mut SidecarRestoreState,
    ) -> Phase {
        self.sidecar_restore_start_cache_refresh_with_mode(
            state,
            CacheRefreshMode::RecoverUnknownCommit,
        )
    }

    fn sidecar_restore_start_cache_refresh_with_mode(
        &mut self,
        state: &mut SidecarRestoreState,
        mode: CacheRefreshMode,
    ) -> Phase {
        let folder = state.common.folder.clone();
        let data_dir = state.common.data_dir.clone();
        let families = state.common.families;
        let tag_item_keys = state.common.tag_item_keys.clone();
        let invalidator = matches!(mode, CacheRefreshMode::RecoverUnknownCommit)
            .then(|| {
                self.edit_preview_cache
                    .as_ref()
                    .map(|cache| cache.invalidator())
            })
            .flatten();
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("sidecar-restore-cache-refresh".to_owned())
            .spawn(move || {
                let warning = invalidator.as_ref().and_then(|handle| {
                    handle
                        .clear_with_completion()
                        .and_then(|rx| {
                            rx.recv().map_err(|_| {
                                "編集プレビューキャッシュの消去完了を確認できませんでした"
                                    .to_string()
                            })?
                        })
                        .err()
                });
                let sidecar = load_current_sidecar_cache(&folder, families);
                let recovered_db_state = matches!(mode, CacheRefreshMode::RecoverUnknownCommit)
                    .then(|| load_recovered_db_state(&data_dir, families, &tag_item_keys));
                let _ = tx.send(CacheRefreshCompletion {
                    sidecar,
                    recovered_db_state,
                    warning,
                });
            });
        if let Err(error) = spawned {
            append_warning(
                &mut state.common.warning,
                format!("サイドカー状態の更新workerを開始できませんでした: {error}"),
            );
            if let Some(warning) = self.disable_sidecar_restore_cache_owner(&state.common.folder) {
                append_warning(&mut state.common.warning, warning);
            }
            if matches!(mode, CacheRefreshMode::RecoverUnknownCommit) && state.common.families.edits
            {
                state.common.effects.comic_changed = true;
            }
            Phase::Resuming
        } else {
            Phase::CacheRefreshing(CacheRefreshing { rx, mode })
        }
    }

    fn apply_sidecar_cache_refresh(
        &mut self,
        common: &mut Common,
        completion: CacheRefreshCompletion,
    ) {
        if let Some(warning) = completion.warning {
            if matches!(common.continuation, ContinuationOwner::Discarded { .. }) {
                self.show_feedback_warning(format!("サイドカー復元: {warning}"));
            }
            append_warning(&mut common.warning, warning);
        }
        match completion.sidecar {
            CacheRefreshResult::Current(sidecar) => {
                if let Some(warning) = self.install_sidecar_restore_cache_owner(sidecar) {
                    append_warning(&mut common.warning, warning);
                }
            }
            CacheRefreshResult::Disabled { sidecar, error } => {
                append_warning(&mut common.warning, error);
                if let Some(warning) = self.install_sidecar_restore_cache_owner(sidecar) {
                    append_warning(&mut common.warning, warning);
                }
            }
        }
        if let Some(recovered) = completion.recovered_db_state {
            // A disconnected commit worker leaves the transaction outcome unknown.  A successful
            // worker snapshot restores authoritative global/index state; a finite read failure is
            // reported without fabricating empty caches or claiming a corrected first display.
            common.effects.comic_changed |= common.families.edits;
            match recovered {
                Ok(recovered) => {
                    if let Some(edit_rollup) = recovered.edit_rollup {
                        common.effects.edits_changed = true;
                        common.effects.edit_rollup = Some(edit_rollup);
                    }
                    if let Some(tag_cache) = recovered.tag_cache {
                        common.effects.tags_changed = true;
                        common.effects.tag_cache = Some(tag_cache);
                    }
                }
                Err(error) => append_warning(&mut common.warning, error),
            }
        }
    }

    fn install_sidecar_restore_cache_owner(
        &mut self,
        sidecar: crate::sidecar::SidecarFile,
    ) -> Option<String> {
        let folder = sidecar.folder().to_path_buf();
        if self
            .sidecars
            .get(&folder)
            .is_some_and(crate::sidecar::SidecarFile::is_dirty)
        {
            return Some(
                "サイドカー原本保護中の未保存変更を保持したため、復元スナップショットをキャッシュへ反映できませんでした"
                    .to_string(),
            );
        }
        self.sidecars.insert(folder, sidecar);
        None
    }

    fn disable_sidecar_restore_cache_owner(&mut self, folder: &Path) -> Option<String> {
        self.install_sidecar_restore_cache_owner(crate::sidecar::SidecarFile::disabled_placeholder(
            folder.to_path_buf(),
        ))
    }

    fn sidecar_restore_finish_terminal(
        &mut self,
        state: &mut SidecarRestoreState,
        sidecar: Option<crate::sidecar::SidecarFile>,
    ) -> Phase {
        let effects = std::mem::take(&mut state.common.effects);
        #[cfg(all(windows, feature = "test-script"))]
        let imported = effects.edits_changed || effects.tags_changed;
        if let Some(sidecar) = sidecar {
            #[cfg(all(windows, feature = "test-script"))]
            let loaded = !sidecar.items().is_empty();
            if let Some(warning) = self.install_sidecar_restore_result(Some(sidecar), effects) {
                append_warning(&mut state.common.warning, warning);
            }
            #[cfg(all(windows, feature = "test-script"))]
            if loaded {
                crate::test_script::publish_sidecar_load(
                    state.common.target_context.serial(),
                    state.common.items_generation,
                );
            }
            #[cfg(all(windows, feature = "test-script"))]
            if imported {
                crate::test_script::publish_sidecar_import(
                    state.common.target_context.serial(),
                    state.common.items_generation,
                );
            }
        } else {
            if let Some(warning) = self.disable_sidecar_restore_cache_owner(&state.common.folder) {
                append_warning(&mut state.common.warning, warning);
            }
            let warning = self.install_sidecar_restore_result(None, effects);
            debug_assert!(warning.is_none());
        }
        Phase::Resuming
    }

    /// Advance the restore state without waiting. Called once per root frame.
    #[cfg(test)]
    pub(crate) fn settle_snapshot_page_index_for_test(&mut self) {
        let Some(state) = self.sidecar_restore.as_mut() else {
            return;
        };
        if let Phase::PreparingPageIndex(preparing) = &mut state.phase {
            assert!(matches!(
                preparing.next,
                PageIndexContinuation::PrepareOnly(_)
            ));
            let index = preparing
                .rx
                .recv_timeout(std::time::Duration::from_secs(30))
                .expect("snapshot identity worker completion");
            let (sender, receiver) = mpsc::channel();
            sender.send(index).unwrap();
            preparing.rx = receiver;
        }
        self.poll_sidecar_restore(&egui::Context::default());
        assert!(
            !self.sidecar_restore_active(),
            "snapshot identity publication must reach terminal"
        );
    }

    pub(crate) fn poll_sidecar_restore(&mut self, ctx: &egui::Context) {
        self.poll_retained_shift_readoption(ctx);
        if self.service_discarded_sidecar_restore(ctx) {
            return;
        }
        let Some(mut state) = self.sidecar_restore.take() else {
            return;
        };
        let target = state.common.target_context;
        #[cfg(windows)]
        {
            if self.projected_viewer_context_id() != target {
                match self.viewer_context_residence(target) {
                    ContextResidence::Mounted | ContextResidence::AtRest => {
                        self.sidecar_restore = Some(state);
                        if let Err(error) = self.with_viewer_context(target, |app| {
                            app.poll_sidecar_restore_projected(ctx)
                        }) {
                            crate::logger::log(format!(
                                "sidecar restore target mount failed context={target:?}: {error:?}"
                            ));
                        }
                    }
                    ContextResidence::Building | ContextResidence::Retiring => {
                        self.sidecar_restore = Some(state);
                        ctx.request_repaint_after(std::time::Duration::from_millis(16));
                    }
                    ContextResidence::Retired | ContextResidence::Unknown => {
                        if state.common.discard_target() {
                            crate::logger::log(format!(
                                "sidecar restore target disappeared context={target:?} residence={:?}",
                                self.viewer_context_residence(target)
                            ));
                        }
                        self.poll_discarded_sidecar_restore(ctx, state);
                    }
                }
                return;
            }
        }
        self.sidecar_restore = Some(state);
        self.poll_sidecar_restore_projected(ctx);
    }

    /// Only the already discarded continuation's global terminal is service work.
    /// Live hydration, retained shift readoption and preview adoption remain UI-owned.
    pub(crate) fn service_discarded_sidecar_restore(&mut self, ctx: &egui::Context) -> bool {
        if !self.sidecar_restore.as_ref().is_some_and(|state| {
            matches!(
                state.common.continuation,
                ContinuationOwner::Discarded { .. }
            )
        }) {
            return false;
        }
        let state = self.sidecar_restore.take().unwrap();
        self.poll_discarded_sidecar_restore(ctx, state);
        true
    }

    pub(super) fn cancel_image_zip_hydration_for_exit(&mut self, owner: ViewerContextId) {
        if let Some(state) = self.sidecar_restore.as_mut()
            && state.common.target_context == owner
            && matches!(&state.common.continuation, ContinuationOwner::Live(continuation)
                if matches!(continuation.navigation_after_hydration,
                    Some(super::MainListAfterHydration::ImageFolderZip { .. })))
        {
            state.common.discard_target();
        }
    }

    pub(super) fn image_zip_discarded_hydration_exit_pending(
        &self,
        owner: ViewerContextId,
    ) -> bool {
        self.sidecar_restore.as_ref().is_some_and(|state| {
            state.common.target_context == owner
                && matches!(
                    state.common.continuation,
                    ContinuationOwner::Discarded { .. }
                )
        })
    }

    fn poll_sidecar_restore_projected(&mut self, ctx: &egui::Context) {
        // Read session ownership before taking its sidecar continuation out of App.
        // This is a fact for this poll, not a persistent viewer/viewport latch.
        let viewer_session_open = self.projected_viewer_session_open();
        let Some(mut state) = self.sidecar_restore.take() else {
            return;
        };
        if !self.sidecar_restore_context_current(&state.common) {
            #[cfg(windows)]
            self.terminate_active_detached_open_before_viewport(
                "sidecar_restore_target_identity_changed",
            );
            if state.common.discard_target() {
                crate::logger::log(format!(
                    "sidecar restore target changed request={} context={:?} generation={}",
                    state.common.request_id,
                    state.common.target_context,
                    state.common.items_generation
                ));
            }
            self.poll_discarded_sidecar_restore(ctx, state);
            return;
        }

        let phase = std::mem::replace(&mut state.phase, Phase::Resuming);
        state.phase = match phase {
            Phase::PreparingPageIndex(preparing) => match preparing.rx.try_recv() {
                Err(TryRecvError::Empty) => Phase::PreparingPageIndex(preparing),
                Err(TryRecvError::Disconnected) => {
                    if matches!(preparing.next, PageIndexContinuation::PrepareOnly(_)) {
                        crate::logger::log("snapshot reading position worker disconnected");
                        self.show_feedback_warning("読書位置の準備workerが停止しました".into());
                        #[cfg(windows)]
                        let had_deferred_fullscreen = state.common.deferred_fullscreen.is_some();
                        state.common.discard_target();
                        self.finish_visible_container_fs_nav_failed();
                        if viewer_session_open {
                            self.close_fullscreen();
                        }
                        #[cfg(windows)]
                        if had_deferred_fullscreen {
                            self.terminate_active_detached_open_before_viewport(
                                "snapshot_page_index_worker_disconnected",
                            );
                        }
                        ctx.request_repaint();
                        return;
                    }
                    crate::logger::log(
                        "reading position worker disconnected; display continuation cancelled",
                    );
                    self.show_feedback_error(
                        "読書位置の準備に失敗しました。一覧を再読み込みしてください".into(),
                    );
                    state.common.discard_target();
                    if self
                        .pdf_enumerate_pending
                        .as_deref()
                        .is_some_and(|pending| {
                            state.common.source_path.as_deref().is_some_and(|source| {
                                crate::folder_tree::path_eq(&pending.0, source)
                            })
                        })
                    {
                        self.pdf_enumerate_pending = None;
                    }
                    if self.zip_enumerate_pending.as_ref().is_some_and(|pending| {
                        state.common.source_path.as_deref().is_some_and(|source| {
                            crate::folder_tree::path_eq(&pending.zip_path, source)
                        })
                    }) {
                        self.zip_enumerate_pending = None;
                    }
                    self.fs_nav_after_pdf_enumerate = None;
                    self.finish_visible_container_fs_nav_failed();
                    #[cfg(windows)]
                    self.terminate_active_detached_open_before_viewport(
                        "page_index_worker_disconnected",
                    );
                    ctx.request_repaint();
                    return;
                }
                Ok(index) => {
                    let previous =
                        std::mem::replace(&mut self.page_identity_index, Arc::new(index));
                    self.retire_smart_folder_payloads([
                        Box::new(previous) as smart_folder::RetiredSmartFolderPayload
                    ]);
                    match preparing.next {
                        PageIndexContinuation::PrepareOnly(publication) => {
                            if matches!(publication, PageIndexPublication::SnapshotListView) {
                                if let Some(snapshot) = self.snapshot.as_mut() {
                                    snapshot.list_view_page_identity_index =
                                        Arc::clone(&self.page_identity_index);
                                }
                            }
                            Phase::Resuming
                        }
                        PageIndexContinuation::RestoreSidecar => Phase::Quiescing(Quiescing {
                            local_adjust_fence: LocalAdjustFence::NotStarted,
                            favorite_started: false,
                        }),
                        PageIndexContinuation::ResumeDisplay => Phase::Resuming,
                    }
                }
            },
            Phase::Checking(mut checking) => match poll_checking_worker(
                &mut checking,
                #[cfg(test)]
                state.checking_relay.as_deref(),
            ) {
                CheckingPoll::Pending => Phase::Checking(checking),
                CheckingPoll::Complete(Err(error)) => {
                    self.clear_sidecar_probe_reuse(&state.common.folder);
                    let reservations = checking
                        .reservations
                        .take()
                        .expect("checking owns flush reservations");
                    let error = reservations
                        .resolve_in_place(&mut self.sidecars, Err(error), false)
                        .expect_err("an explicit checking error cannot resolve successfully");
                    self.report_sidecar_restore_flush_failure(error);
                    state.common.warning = Some("サイドカーの確認workerが停止しました".into());
                    Phase::Resuming
                }
                CheckingPoll::Complete(Ok(worker)) => {
                    let reservations = checking
                        .reservations
                        .take()
                        .expect("checking owns flush reservations");
                    let mut proof_candidate = worker.proof_candidate;
                    let retained_parents = self.rename_retained_sidecar_parents();
                    if let Err(error) = reservations.resolve_in_place_retaining(
                        &mut self.sidecars,
                        worker.flush,
                        state.common.clear_sidecar_cache_after_flush,
                        &retained_parents,
                    ) {
                        self.report_sidecar_restore_flush_failure(error);
                        state.common.warning = Some(
                            "サイドカー保存が完了しなかったため、中央DBから表示を続けます"
                                .to_string(),
                        );
                        self.clear_sidecar_probe_reuse(&state.common.folder);
                        self.retire_sidecar_probe_proofs(proof_candidate);
                        Phase::Resuming
                    } else {
                        if crate::perf::is_enabled() {
                            let result = worker
                                .probe
                                .as_ref()
                                .map(crate::sidecar_import::SidecarImportProbe::result);
                            crate::perf::event(
                                "nav",
                                "sli_sidecar_reuse_check",
                                None,
                                state.common.request_id,
                                &[
                                    (
                                        "worker_reused",
                                        serde_json::Value::from(worker.reuse.reused()),
                                    ),
                                    ("reason", serde_json::Value::from(worker.reuse.label())),
                                    (
                                        "probe_ms",
                                        serde_json::Value::from(result.map_or(0.0, |result| {
                                            result.probe_elapsed.as_secs_f64() * 1000.0
                                        })),
                                    ),
                                    (
                                        "load_ms",
                                        serde_json::Value::from(result.map_or(0.0, |result| {
                                            result.load_elapsed.as_secs_f64() * 1000.0
                                        })),
                                    ),
                                    (
                                        "prepare_ms",
                                        serde_json::Value::from(result.map_or(0.0, |result| {
                                            result.prepare_elapsed.as_secs_f64() * 1000.0
                                        })),
                                    ),
                                ],
                            );
                        }
                        let probe = worker.probe.expect("successful flush includes a probe");
                        let action = match probe {
                            crate::sidecar_import::SidecarImportProbe::Current {
                                sidecar,
                                result,
                                ..
                            } => {
                                let install_warning =
                                    self.install_sidecar_restore_cache_owner(sidecar);
                                let owner_installed = install_warning.is_none();
                                let request_adopted = owner_installed
                                    && !state.common.continuation.cancel().load(Ordering::Relaxed)
                                    && matches!(
                                        &state.common.continuation,
                                        ContinuationOwner::Live(_)
                                    );
                                let result_failed = probe_result_has_failure(&result);
                                let proof_apply = reuse_proof_apply(
                                    worker.reuse,
                                    request_adopted,
                                    proof_candidate.is_some(),
                                    self.smart_folder_retired_payloads.is_empty(),
                                    install_warning.is_some() || result_failed,
                                );
                                let mut proof_published = false;
                                if let Some(warning) = install_warning {
                                    append_warning(&mut state.common.warning, warning);
                                }
                                if result_failed {
                                    append_warning(
                                        &mut state.common.warning,
                                        probe_result_warning(&result),
                                    );
                                }
                                match proof_apply {
                                    ReuseProofApply::PublishCandidate => {
                                        let proof =
                                            proof_candidate.take().expect("checked candidate");
                                        let retired = self.sidecar_probe_reuse.publish(proof);
                                        self.retire_sidecar_probe_proofs(retired);
                                        proof_published = true;
                                    }
                                    ReuseProofApply::PreserveExisting => {
                                        // Do not call `publish`: an unadopted warm result must not
                                        // become the most-recently-used cache entry.
                                        self.retire_sidecar_probe_proofs(proof_candidate.take());
                                    }
                                    ReuseProofApply::EvictExisting => {
                                        self.clear_sidecar_probe_reuse(&state.common.folder);
                                        // The writable owner has a separate outer map. Retire the
                                        // unused proof on a worker so its last map drop stays off UI.
                                        self.retire_sidecar_probe_proofs(proof_candidate.take());
                                    }
                                }
                                if crate::perf::is_enabled() {
                                    crate::perf::event(
                                        "nav",
                                        "sli_sidecar_reuse_apply",
                                        None,
                                        state.common.request_id,
                                        &[
                                            (
                                                "worker_reused",
                                                serde_json::Value::from(worker.reuse.reused()),
                                            ),
                                            (
                                                "request_adopted",
                                                serde_json::Value::from(request_adopted),
                                            ),
                                            (
                                                "proof_published",
                                                serde_json::Value::from(proof_published),
                                            ),
                                        ],
                                    );
                                }
                                if worker.reuse.reused() && request_adopted {
                                    crate::logger::log(format!(
                                        "sidecar restore adopted reused parse request={} proof_published={} folder={}",
                                        state.common.request_id,
                                        proof_published,
                                        state.common.folder.display()
                                    ));
                                }
                                RequiredAction::Resume
                            }
                            crate::sidecar_import::SidecarImportProbe::ImportRequired {
                                result,
                            } => {
                                self.clear_sidecar_probe_reuse(&state.common.folder);
                                RequiredAction::Import {
                                    edits: result.edits == crate::sidecar_import::SidecarProbeFamilyOutcome::ImportRequired,
                                }
                            }
                            crate::sidecar_import::SidecarImportProbe::MarkerClearRequired {
                                ..
                            } => {
                                self.clear_sidecar_probe_reuse(&state.common.folder);
                                RequiredAction::ClearMissingMarkers
                            }
                            crate::sidecar_import::SidecarImportProbe::SourceChanged {
                                error,
                                ..
                            } => {
                                self.clear_sidecar_probe_reuse(&state.common.folder);
                                state.common.warning = Some(error);
                                if state.common.source_change_reprobe {
                                    if let Some(warning) = self
                                        .disable_sidecar_restore_cache_owner(&state.common.folder)
                                    {
                                        append_warning(&mut state.common.warning, warning);
                                    }
                                    RequiredAction::Resume
                                } else {
                                    state.common.source_change_reprobe = true;
                                    RequiredAction::Reprobe
                                }
                            }
                            crate::sidecar_import::SidecarImportProbe::Cancelled { .. } => {
                                self.clear_sidecar_probe_reuse(&state.common.folder);
                                state.common.warning =
                                    Some("サイドカー復元が取り消されました".into());
                                RequiredAction::RefreshCache
                            }
                            crate::sidecar_import::SidecarImportProbe::Failed { error, .. } => {
                                self.clear_sidecar_probe_reuse(&state.common.folder);
                                state.common.warning = Some(error);
                                RequiredAction::RefreshCache
                            }
                        };
                        self.retire_sidecar_probe_proofs(proof_candidate);
                        match action {
                            RequiredAction::Resume => Phase::Resuming,
                            RequiredAction::Import { .. } | RequiredAction::ClearMissingMarkers => {
                                self.sidecar_restore_start_running(&mut state, action)
                            }
                            RequiredAction::Reprobe => {
                                self.sidecar_restore_start_checking(&mut state)
                            }
                            RequiredAction::RefreshCache => {
                                self.sidecar_restore_start_cache_refresh(&mut state)
                            }
                        }
                    }
                }
            },
            Phase::Quiescing(mut quiescing) => {
                let mut terminal_error = None;
                if matches!(quiescing.local_adjust_fence, LocalAdjustFence::NotStarted) {
                    quiescing.local_adjust_fence = match self.local_adjust_write_handle.as_ref() {
                        Some(handle) => match handle.enqueue_fence() {
                            Ok(rx) => LocalAdjustFence::Waiting(rx),
                            Err(error) => {
                                terminal_error = Some(error);
                                LocalAdjustFence::Reached
                            }
                        },
                        None => LocalAdjustFence::Reached,
                    };
                }
                if let LocalAdjustFence::Waiting(rx) = &quiescing.local_adjust_fence {
                    match rx.try_recv() {
                        Ok(()) => quiescing.local_adjust_fence = LocalAdjustFence::Reached,
                        Err(crossbeam_channel::TryRecvError::Empty) => {}
                        Err(crossbeam_channel::TryRecvError::Disconnected) => {
                            terminal_error =
                                Some("補正レイヤー保存の完了を確認できませんでした".into());
                        }
                    }
                }
                if !quiescing.favorite_started {
                    // Results already queued belong to commands that predate this restore.
                    // Drain them before appending the debounced Set commands so failures retain
                    // the writer's FIFO order in the state-owned recovery list.
                    let prior_results: Vec<_> = self
                        .favorite_view_store_writer
                        .as_ref()
                        .map(|writer| std::iter::from_fn(|| writer.try_recv()).collect())
                        .unwrap_or_default();
                    for result in prior_results {
                        match result {
                            crate::favorite_view_state::FavoriteViewStoreResult::Persisted {
                                command,
                                result,
                            } => {
                                if result.is_err() {
                                    state.common.favorite_failures.push(command);
                                }
                            }
                            crate::favorite_view_state::FavoriteViewStoreResult::Copied {
                                id,
                                state,
                            } => {
                                self.favorite_view_states.insert(id, state);
                            }
                        }
                    }
                    for (id, favorite_state) in self.favorite_view_writes.take_all() {
                        let command = crate::favorite_view_state::FavoriteViewStoreCommand::Set {
                            id,
                            state: favorite_state,
                        };
                        if let Err(error) = self.submit_favorite_view_store(command.clone()) {
                            crate::logger::log(format!(
                                "favorite view state submit failed during sidecar restore: {error}"
                            ));
                            state.common.favorite_failures.push(command);
                        }
                    }
                    quiescing.favorite_started = true;
                }
                // The worker publishes its result before advancing `done`.  Observe busy with
                // Acquire first, then drain: a false observation guarantees every prior result
                // is already visible and therefore consumed in this frame.
                let favorite_busy_before_drain = self
                    .favorite_view_store_writer
                    .as_ref()
                    .is_some_and(|writer| writer.is_busy());
                let results: Vec<_> = self
                    .favorite_view_store_writer
                    .as_ref()
                    .map(|writer| std::iter::from_fn(|| writer.try_recv()).collect())
                    .unwrap_or_default();
                for result in results {
                    match result {
                        crate::favorite_view_state::FavoriteViewStoreResult::Persisted {
                            command,
                            result,
                        } => {
                            if result.is_err() {
                                state.common.favorite_failures.push(command);
                            }
                        }
                        crate::favorite_view_state::FavoriteViewStoreResult::Copied {
                            id,
                            state,
                        } => {
                            self.favorite_view_states.insert(id, state);
                        }
                    }
                }
                if let Some(error) = terminal_error {
                    state.common.warning = Some(error);
                    Phase::Resuming
                } else {
                    match self.sidecar_restore_has_conflicting_work(state.common.families.tags) {
                        Ok(conflicting)
                            if quiescence_barrier_ready(
                                matches!(quiescing.local_adjust_fence, LocalAdjustFence::Reached),
                                self.local_adjust_write_pending.is_empty(),
                                favorite_busy_before_drain,
                                conflicting,
                            ) =>
                        {
                            self.sidecar_restore_start_checking(&mut state)
                        }
                        Ok(_) => Phase::Quiescing(quiescing),
                        Err(error) => {
                            state.common.warning = Some(error);
                            Phase::Resuming
                        }
                    }
                }
            }
            Phase::Running(running) => match running.rx.try_recv() {
                Err(TryRecvError::Empty) => Phase::Running(running),
                Err(TryRecvError::Disconnected) => {
                    state.common.warning = Some("サイドカー復元workerが停止しました".into());
                    self.sidecar_restore_start_unknown_commit_recovery(&mut state)
                }
                Ok(result) => {
                    self.poll_edit_preview_cache(ctx);
                    let terminal = restore_terminal(result);
                    state.common.effects.merge(terminal.effects);
                    if let Some(warning) = terminal.warning {
                        append_warning(&mut state.common.warning, warning);
                    }
                    if let Some(error) = terminal.source_changed {
                        append_warning(&mut state.common.warning, error);
                        if state.common.source_change_reprobe {
                            self.sidecar_restore_start_cache_refresh(&mut state)
                        } else {
                            // The pre-import cache owner no longer proves the disk source. Disable
                            // it before the strict re-probe so no intervening save can roll the
                            // sidecar back if the refresh itself fails.
                            if let Some(warning) =
                                self.disable_sidecar_restore_cache_owner(&state.common.folder)
                            {
                                append_warning(&mut state.common.warning, warning);
                            }
                            state.common.source_change_reprobe = true;
                            self.sidecar_restore_start_checking(&mut state)
                        }
                    } else {
                        match terminal.sidecar {
                            Some(sidecar) => {
                                self.sidecar_restore_finish_terminal(&mut state, Some(sidecar))
                            }
                            None => self.sidecar_restore_start_cache_refresh(&mut state),
                        }
                    }
                }
            },
            Phase::CacheRefreshing(refreshing) => match refreshing.rx.try_recv() {
                Err(TryRecvError::Empty) => Phase::CacheRefreshing(refreshing),
                Err(TryRecvError::Disconnected) => {
                    append_warning(
                        &mut state.common.warning,
                        "サイドカー状態の更新workerが停止しました".into(),
                    );
                    if let Some(warning) =
                        self.disable_sidecar_restore_cache_owner(&state.common.folder)
                    {
                        append_warning(&mut state.common.warning, warning);
                    }
                    if matches!(refreshing.mode, CacheRefreshMode::RecoverUnknownCommit)
                        && state.common.families.edits
                    {
                        state.common.effects.comic_changed = true;
                    }
                    Phase::Resuming
                }
                Ok(result) => {
                    self.poll_edit_preview_cache(ctx);
                    self.apply_sidecar_cache_refresh(&mut state.common, result);
                    Phase::Resuming
                }
            },
            Phase::Resuming => Phase::Resuming,
        };
        let mut keep = !matches!(state.phase, Phase::Resuming);
        if !keep && let Some(restore) = state.common.book_restore.as_mut() {
            match self.poll_book_shift_restore(restore) {
                Ok(false) => keep = true,
                Ok(true) => state.common.book_restore = None,
                Err(error) => {
                    crate::logger::log(format!("book shift restore failed: {error}"));
                    self.show_feedback_warning(format!(
                        "見開き調整を復元できませんでした: {error}"
                    ));
                    state.common.book_restore = None;
                }
            }
        }
        if !keep {
            let nav = if self.slideshow_shuffle_active() {
                Arc::new(crate::ui_helpers::still_image_display_indices(
                    &self.items,
                    self.current_reader_order(),
                ))
            } else {
                self.get_nav_indices()
            };
            self.spread_shift.resolve(&self.page_identity_index, &nav);
        }

        if keep {
            self.sidecar_restore = Some(state);
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
            return;
        }

        if let ContinuationOwner::IndexOnly { after_prepare, .. } = &mut state.common.continuation {
            let mut after_prepare = std::mem::take(after_prepare);
            if let IndexOnlyAfterPrepare::OpenArchiveBook(deferred) = &mut after_prepare {
                self.capture_deferred_book_resume(deferred);
            }
            if let Some(warning) = state.common.warning.take() {
                crate::logger::log(format!("snapshot page index preparation: {warning}"));
                self.show_feedback_warning(warning);
            }
            if let Some(deferred) = state.common.deferred_fullscreen.take() {
                if deferred.matches_item(&self.items) {
                    self.resume_sidecar_deferred_fullscreen(ctx, deferred);
                } else {
                    #[cfg(windows)]
                    self.terminate_active_detached_open_before_viewport(
                        "snapshot_page_index_deferred_identity_mismatch",
                    );
                }
            }
            self.spread_shift.finish_fenced_book_resume();
            if let IndexOnlyAfterPrepare::OpenArchiveBook(deferred) = after_prepare {
                self.complete_deferred_book_composition_open(deferred);
            }
            ctx.request_repaint();
            return;
        }

        // A family transaction may already be committed when the other family reports
        // SourceChanged/Cancelled. Preserve those concrete effects across the one-shot re-probe
        // and apply them before the DB-hydration continuation even when no snapshot is installable.
        let effects = std::mem::take(&mut state.common.effects);
        let warning = self.install_sidecar_restore_result(None, effects);
        debug_assert!(warning.is_none());
        if let Some(warning) = state.common.warning.take() {
            crate::logger::log(format!("sidecar restore terminal warning: {warning}"));
            self.show_feedback_warning(format!("サイドカー復元: {warning}"));
        }
        // Only this still-current owner can grant selection. Do this before taking its
        // continuation; a cancelled/replaced/missing target grants no selection at all.
        let explicit_selection = self.sidecar_restore_explicit_selection(&state.common);
        let deferred = state.common.deferred_fullscreen.take();
        let favorite_failures = std::mem::take(&mut state.common.favorite_failures);
        let continuation = state.common.continuation.take_live();
        let continuation_discarded = continuation.is_none();
        self.resume_metadata_transfer_context_readers();
        if let Some(mut continuation) = continuation {
            if let FirstDisplayAction::ArchiveBook(deferred) =
                &mut continuation.first_display_action
            {
                // Keep the request's saved/unsaved position from this hydration fence before
                // first display can transfer it to composition or retire the fenced result.
                self.capture_deferred_book_resume(deferred);
            }
            self.resume_loading_items_after_sidecar(
                continuation,
                &state.common.modal_observation,
                explicit_selection,
            );
        }
        for command in favorite_failures {
            self.restore_failed_favorite_command(command);
        }
        let mut deferred_identity_mismatch = false;
        if let Some(deferred) = deferred {
            if self
                .items
                .get(deferred.idx)
                .is_some_and(|item| item.perf_key() == deferred.item_key)
            {
                self.resume_sidecar_deferred_fullscreen(ctx, deferred);
            } else {
                deferred_identity_mismatch = true;
            }
        }
        #[cfg(windows)]
        if continuation_discarded || deferred_identity_mismatch {
            self.terminate_active_detached_open_before_viewport(if continuation_discarded {
                "sidecar_restore_continuation_discarded"
            } else {
                "sidecar_restore_deferred_identity_mismatch"
            });
        }
        self.spread_shift.finish_fenced_book_resume();
        ctx.request_repaint();
    }

    fn resume_sidecar_deferred_fullscreen(
        &mut self,
        ctx: &egui::Context,
        deferred: DeferredFullscreen,
    ) {
        if let Some(purpose) = deferred.slideshow_purpose {
            let super::book_composition_permission::BookTargetPurpose::FirstInBook(Some(round)) =
                purpose
            else {
                unreachable!("only prospective slideshow rounds transfer to sidecar restore");
            };
            // Stop/restart retires the old round's authority, even when the
            // numeric destination and item identity are unchanged.
            if !self.slideshow_playing
                || !self
                    .slideshow_shuffle
                    .as_ref()
                    .is_some_and(|shuffle| shuffle.seed == round.from_seed)
            {
                return;
            }
            self.complete_book_slideshow_target(ctx, deferred.idx, None, purpose);
            return;
        }
        self.open_fullscreen_with_metadata_boundary_and_adoption_and_landing(
            deferred.idx,
            deferred.trigger,
            deferred.requested_materialization,
            deferred.load_contract,
            None,
            deferred.metadata_boundary,
            deferred.resume_notice,
            deferred.viewer_adoption,
            deferred.landing,
        );
    }

    /// Finish an orphaned restore without ever applying its snapshot or continuation to another
    /// viewer generation.  Quiescing owns no moved sidecar cache values, while later phases keep
    /// their App-global worker/owner pair alive until its terminal result has been observed.
    fn poll_discarded_sidecar_restore(
        &mut self,
        ctx: &egui::Context,
        mut state: Box<SidecarRestoreState>,
    ) {
        let phase = std::mem::replace(&mut state.phase, Phase::Resuming);
        let terminal = match phase {
            Phase::PreparingPageIndex(preparing) => match preparing.rx.try_recv() {
                Err(TryRecvError::Empty) => {
                    state.phase = Phase::PreparingPageIndex(preparing);
                    false
                }
                Ok(index) => {
                    self.retire_smart_folder_payloads([
                        Box::new(index) as smart_folder::RetiredSmartFolderPayload
                    ]);
                    true
                }
                Err(TryRecvError::Disconnected) => true,
            },
            Phase::Quiescing(_) | Phase::Resuming => true,
            Phase::Checking(mut checking) => match poll_checking_worker(
                &mut checking,
                #[cfg(test)]
                state.checking_relay.as_deref(),
            ) {
                CheckingPoll::Pending => {
                    state.phase = Phase::Checking(checking);
                    false
                }
                CheckingPoll::Complete(Err(error)) => {
                    let reservations = checking
                        .reservations
                        .take()
                        .expect("checking owns flush reservations");
                    let error = reservations
                        .resolve_in_place(
                            &mut self.sidecars,
                            Err(format!(
                                "sidecar restore checking worker stopped after target disposal: {error}"
                            )),
                            false,
                        )
                        .expect_err("an explicit checking error cannot resolve successfully");
                    self.report_sidecar_restore_flush_failure(error);
                    true
                }
                CheckingPoll::Complete(Ok(worker)) => {
                    let reservations = checking
                        .reservations
                        .take()
                        .expect("checking owns flush reservations");
                    self.retire_sidecar_probe_proofs(worker.proof_candidate);
                    let retained_parents = self.rename_retained_sidecar_parents();
                    if let Err(error) = reservations.resolve_in_place_retaining(
                        &mut self.sidecars,
                        worker.flush,
                        state.common.clear_sidecar_cache_after_flush,
                        &retained_parents,
                    ) {
                        self.report_sidecar_restore_flush_failure(error);
                        true
                    } else {
                        match worker.probe {
                            Some(crate::sidecar_import::SidecarImportProbe::Current {
                                sidecar,
                                ..
                            }) => {
                                if let Some(warning) =
                                    self.install_sidecar_restore_cache_owner(sidecar)
                                {
                                    append_warning(&mut state.common.warning, warning);
                                }
                                true
                            }
                            Some(_) | None => {
                                state.phase = self.sidecar_restore_start_cache_refresh(&mut state);
                                false
                            }
                        }
                    }
                }
            },
            Phase::Running(running) => match running.rx.try_recv() {
                Err(TryRecvError::Empty) => {
                    state.phase = Phase::Running(running);
                    false
                }
                Err(TryRecvError::Disconnected) => {
                    append_warning(
                        &mut state.common.warning,
                        "サイドカー復元workerの取消完了を確認できませんでした".into(),
                    );
                    state.phase = self.sidecar_restore_start_unknown_commit_recovery(&mut state);
                    false
                }
                Ok(result) => {
                    self.poll_edit_preview_cache(ctx);
                    if let RunningWorkerResult::Warning(_, warning) = &result {
                        self.show_feedback_warning(format!("サイドカー復元: {warning}"));
                    }
                    let result = restore_terminal(result);
                    state.common.effects.merge(result.effects);
                    // A Current snapshot is the folder-global sidecar cache owner even when its
                    // viewer continuation disappeared.  Keep it so a later ordinary save cannot
                    // rewrite the just-committed disk/marker state from the pre-import owner.
                    if let Some(sidecar) = result.sidecar {
                        if let Some(warning) = self.install_sidecar_restore_cache_owner(sidecar) {
                            append_warning(&mut state.common.warning, warning);
                        }
                        if let Some(warning) = result.warning {
                            append_warning(&mut state.common.warning, warning);
                        }
                        if let Some(error) = result.source_changed {
                            append_warning(&mut state.common.warning, error);
                        }
                        true
                    } else {
                        if let Some(warning) = result.warning {
                            append_warning(&mut state.common.warning, warning);
                        }
                        if let Some(error) = result.source_changed {
                            append_warning(&mut state.common.warning, error);
                        }
                        state.phase = self.sidecar_restore_start_cache_refresh(&mut state);
                        false
                    }
                }
            },
            Phase::CacheRefreshing(refreshing) => match refreshing.rx.try_recv() {
                Err(TryRecvError::Empty) => {
                    state.phase = Phase::CacheRefreshing(refreshing);
                    false
                }
                Err(TryRecvError::Disconnected) => {
                    append_warning(
                        &mut state.common.warning,
                        "サイドカー状態の更新workerが停止しました".into(),
                    );
                    if let Some(warning) =
                        self.disable_sidecar_restore_cache_owner(&state.common.folder)
                    {
                        append_warning(&mut state.common.warning, warning);
                    }
                    if matches!(refreshing.mode, CacheRefreshMode::RecoverUnknownCommit)
                        && state.common.families.edits
                    {
                        state.common.effects.comic_changed = true;
                    }
                    true
                }
                Ok(result) => {
                    self.poll_edit_preview_cache(ctx);
                    self.apply_sidecar_cache_refresh(&mut state.common, result);
                    true
                }
            },
        };

        if !terminal {
            self.sidecar_restore = Some(state);
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
            return;
        }

        // DB transactions are folder-global even if their viewer disappears before the worker
        // result is consumed.  Invalidate only the process-global consumers here; target grid/tag
        // hydration and smart-folder work belong to the discarded continuation and must not leak
        // into whichever sibling context happens to be mounted now.
        let effects = std::mem::take(&mut state.common.effects);
        self.apply_sidecar_restore_global_effects(effects);
        self.resume_metadata_transfer_context_readers();
        for command in std::mem::take(&mut state.common.favorite_failures) {
            self.restore_failed_favorite_command(command);
        }
        if let Some(warning) = state.common.warning.take() {
            crate::logger::log(format!(
                "sidecar restore discarded target terminal warning: {warning}"
            ));
        }
        ctx.request_repaint();
    }

    fn install_sidecar_restore_result(
        &mut self,
        sidecar: Option<crate::sidecar::SidecarFile>,
        mut effects: RestoreEffects,
    ) -> Option<String> {
        let warning = sidecar.and_then(|sidecar| self.install_sidecar_restore_cache_owner(sidecar));
        let live_effects = RestoreEffects {
            edits_changed: effects.edits_changed,
            tags_changed: effects.tags_changed,
            comic_changed: false,
            edit_delta: crate::sidecar_import::EditImportDelta::default(),
            tag_delta: std::mem::take(&mut effects.tag_delta),
            edit_rollup: None,
            tag_cache: effects.tag_cache.take(),
        };
        self.apply_sidecar_restore_global_effects(effects);
        self.apply_sidecar_restore_live_context_effects(live_effects);
        warning
    }

    fn apply_sidecar_restore_global_effects(&mut self, mut effects: RestoreEffects) {
        if effects.tags_changed {
            // Tag catalog, facet counts, picker suggestions, and native-overlay conversions are
            // process-global. Invalidate them even when the target viewer disappeared after the
            // transaction committed; target-local tag hydration stays in the live continuation.
            self.invalidate_tag_apply_suggestions();
        }
        if effects.comic_changed {
            self.comic_docs.clear();
        }
        if let Some(snapshot) = effects.edit_rollup.take() {
            self.adjusted_page_keys = snapshot.adjusted;
            self.local_adjust_page_keys = snapshot.local_adjusted;
            self.mask_page_keys = snapshot.masked;
            self.conceal_page_keys = snapshot.concealed;
            self.comic_page_keys = snapshot.comic;
            self.replace_rotation_page_owner(snapshot.rotated);
            self.export_crop_page_keys = snapshot.cropped;
        }
        self.invalidate_thumb_adjust_for_page_keys(
            &effects.edit_delta.adjusted.iter().cloned().collect(),
        );
        self.reconcile_pinned_adjustment_refreshes();
        self.adjusted_page_keys.extend(effects.edit_delta.adjusted);
        self.mask_page_keys.extend(effects.edit_delta.masked);
        self.conceal_page_keys.extend(effects.edit_delta.concealed);
        self.local_adjust_page_keys
            .extend(effects.edit_delta.local_adjusted);
        self.export_crop_page_keys
            .extend(effects.edit_delta.cropped);
        self.comic_page_keys.extend(effects.edit_delta.comic);
    }

    fn apply_sidecar_restore_live_context_effects(&mut self, mut effects: RestoreEffects) {
        let rebuild_visible = effects.edits_changed || effects.tags_changed;
        if effects.edits_changed {
            self.schedule_current_smart_folder_metadata_refresh(
                smart_folder::SmartFolderMetadataDependency::Edits,
            );
        }
        if effects.tags_changed {
            if let Some(tags) = effects.tag_cache.take() {
                self.replace_tags_cache(tags);
            }
            for (item_key, tags) in effects.tag_delta {
                self.set_tags_cache_entry(item_key, tags);
            }
            self.schedule_current_smart_folder_metadata_refresh(
                smart_folder::SmartFolderMetadataDependency::Tags,
            );
        }
        if rebuild_visible {
            // The facet result was built before recovery. Re-evaluate it from the imported
            // in-memory keys before the first-display continuation restores selection/scroll.
            self.rebuild_visible_indices_preserving_facet_scope();
        }
    }

    fn restore_failed_favorite_command(
        &mut self,
        command: crate::favorite_view_state::FavoriteViewStoreCommand,
    ) {
        match command {
            crate::favorite_view_state::FavoriteViewStoreCommand::Set { id, state } => {
                if self.favorite_view_states.get(&id) == Some(&state) {
                    self.favorite_view_writes.defer_command_at(
                        crate::favorite_view_state::FavoriteViewStoreCommand::Set { id, state },
                        std::time::Instant::now(),
                    );
                }
            }
            command @ crate::favorite_view_state::FavoriteViewStoreCommand::Remove { id } => {
                if !self.favorite_view_states.contains_key(&id) {
                    self.favorite_view_writes
                        .defer_command_at(command, std::time::Instant::now());
                }
            }
            command @ crate::favorite_view_state::FavoriteViewStoreCommand::Clear => {
                if self.favorite_view_states.is_empty() {
                    self.favorite_view_writes
                        .defer_command_at(command, std::time::Instant::now());
                }
            }
        }
    }
}

fn load_current_sidecar_cache(
    folder: &Path,
    families: crate::sidecar_import::ImportFamilies,
) -> CacheRefreshResult {
    let disabled = |error: String| CacheRefreshResult::Disabled {
        sidecar: crate::sidecar::SidecarFile::disabled_placeholder(folder.to_path_buf()),
        error,
    };
    match crate::sidecar::SidecarFile::load_for_import(folder) {
        crate::sidecar::SidecarImportLoad::Loaded(loaded) => {
            // Cache recovery is a self-contained cleanup operation.  It must outlive a target
            // continuation cancellation so an orphaned restore still resolves the folder-global
            // owner instead of unnecessarily disabling a stable sidecar.
            let cleanup_cancel = AtomicBool::new(false);
            match crate::sidecar_import::validate_cache_snapshot(loaded, families, &cleanup_cancel)
            {
                crate::sidecar_import::SidecarCacheValidation::Current(sidecar) => {
                    CacheRefreshResult::Current(sidecar)
                }
                crate::sidecar_import::SidecarCacheValidation::ValidationFailed {
                    sidecar,
                    error,
                } => CacheRefreshResult::Disabled { sidecar, error },
                crate::sidecar_import::SidecarCacheValidation::SourceChanged(error) => disabled(
                    format!("サイドカー状態の更新中にsourceが変わりました: {error}"),
                ),
                crate::sidecar_import::SidecarCacheValidation::Cancelled => {
                    disabled("サイドカー状態の更新が取り消されました".to_string())
                }
                crate::sidecar_import::SidecarCacheValidation::Failed(error) => disabled(format!(
                    "サイドカー状態の検証を完了できませんでした: {error}"
                )),
            }
        }
        crate::sidecar::SidecarImportLoad::Missing { sidecar } => {
            match crate::sidecar::revalidate_missing_import_source(folder) {
                Ok(()) => CacheRefreshResult::Current(sidecar),
                Err(error) => disabled(format!(
                    "サイドカー状態の更新中にmissing sourceが変わりました: {error}"
                )),
            }
        }
        crate::sidecar::SidecarImportLoad::Unreadable { error, .. }
        | crate::sidecar::SidecarImportLoad::Corrupt { error, .. } => {
            disabled(format!("サイドカー状態を読み直せませんでした: {error}"))
        }
        crate::sidecar::SidecarImportLoad::UnsupportedVersion { version, .. } => disabled(format!(
            "サイドカーはこの版より新しい形式です (version={version})"
        )),
        crate::sidecar::SidecarImportLoad::WriterFailed { .. } => {
            disabled("サイドカーwriterが以前の保存に失敗しています".to_string())
        }
        crate::sidecar::SidecarImportLoad::ChangedDuringRead { .. } => {
            disabled("サイドカー状態の読取中にsourceが変わりました".to_string())
        }
    }
}

fn probe_result_has_failure(result: &crate::sidecar_import::SidecarProbeResult) -> bool {
    result.source_validation_error.is_some()
        || matches!(
            result.edits,
            crate::sidecar_import::SidecarProbeFamilyOutcome::Failed(_)
        )
        || matches!(
            result.tags,
            crate::sidecar_import::SidecarProbeFamilyOutcome::Failed(_)
        )
}

#[expect(
    deprecated,
    reason = "Retain the compatibility IME cancellation edge while discarding modal semantic input"
)]
fn sidecar_restore_retains_egui_event(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::Key { pressed: false, .. }
            | egui::Event::PointerButton { pressed: false, .. }
            | egui::Event::PointerButtonReleased { .. }
            | egui::Event::PointerGone
            | egui::Event::Touch {
                phase: egui::TouchPhase::End | egui::TouchPhase::Cancel,
                ..
            }
            | egui::Event::Ime(egui::ImeEvent::Disabled)
    )
}

fn probe_result_warning(result: &crate::sidecar_import::SidecarProbeResult) -> String {
    if let Some(error) = &result.source_validation_error {
        return error.clone();
    }
    [&result.edits, &result.tags]
        .into_iter()
        .filter_map(|outcome| match outcome {
            crate::sidecar_import::SidecarProbeFamilyOutcome::Failed(error) => Some(error.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn load_edit_rollup_snapshot(data_dir: &Path) -> Result<EditRollupSnapshot, String> {
    crate::metadata_transfer::load_import_page_state_snapshot(data_dir)
        .map_err(|error| error.to_string())
}

fn load_tag_cache_snapshot(
    data_dir: &Path,
    item_keys: &[String],
) -> Result<std::collections::HashMap<String, Vec<String>>, String> {
    let connection = rusqlite::Connection::open_with_flags(
        data_dir.join("tags.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
            | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|error| error.to_string())?;
    let mut loaded = std::collections::HashMap::<String, Vec<String>>::new();
    for chunk in item_keys.chunks(500) {
        let placeholders = (0..chunk.len())
            .map(|idx| format!("?{}", idx + 1))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT item_key, tag FROM item_tags WHERE item_key IN ({placeholders}) \
             ORDER BY item_key ASC, applied_at ASC, tag COLLATE NOCASE ASC"
        );
        let mut statement = connection
            .prepare(&sql)
            .map_err(|error| error.to_string())?;
        let params = chunk
            .iter()
            .map(|key| key as &dyn rusqlite::ToSql)
            .collect::<Vec<_>>();
        let rows = statement
            .query_map(rusqlite::params_from_iter(params), |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|error| error.to_string())?;
        for row in rows {
            let (item_key, tag) = row.map_err(|error| error.to_string())?;
            loaded
                .entry(item_key)
                .or_default()
                .push(crate::tags_db::format_display_tag(&tag));
        }
    }
    for key in item_keys {
        loaded.entry(key.clone()).or_default();
    }
    Ok(loaded)
}

fn load_recovered_db_state(
    data_dir: &Path,
    families: crate::sidecar_import::ImportFamilies,
    item_keys: &[String],
) -> Result<RecoveredDbState, String> {
    const ATTEMPTS: usize = 3;
    let mut last_error = String::new();
    for attempt in 0..ATTEMPTS {
        match (
            families
                .edits
                .then(|| load_edit_rollup_snapshot(data_dir))
                .transpose(),
            families
                .tags
                .then(|| load_tag_cache_snapshot(data_dir, item_keys))
                .transpose(),
        ) {
            (Ok(edit_rollup), Ok(tag_cache)) => {
                return Ok(RecoveredDbState {
                    edit_rollup,
                    tag_cache,
                });
            }
            (edit, tags) => {
                let edit = edit.err().map(|error| format!("edit index: {error}"));
                let tags = tags.err().map(|error| format!("tag cache: {error}"));
                last_error = [edit, tags]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join("; ");
            }
        }
        if attempt + 1 < ATTEMPTS {
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }
    Err(format!(
        "復元workerの結果が不明で、中央DB状態を{ATTEMPTS}回読み直しても確認できませんでした: {last_error}"
    ))
}

fn restore_terminal(result: RunningWorkerResult) -> RestoreTerminal {
    match result {
        RunningWorkerResult::Warning(result, warning) => {
            let mut terminal = restore_terminal(*result);
            append_warning(&mut terminal.warning, warning);
            terminal
        }
        RunningWorkerResult::Import(Ok(
            crate::sidecar_import::SidecarImportCompletion::Current { sidecar, result },
        )) => {
            let warning = import_result_warning(&result);
            RestoreTerminal {
                effects: import_result_effects(result),
                warning,
                sidecar: Some(sidecar),
                source_changed: None,
            }
        }
        RunningWorkerResult::Import(Ok(
            crate::sidecar_import::SidecarImportCompletion::SourceChanged { error, result },
        )) => {
            let warning = import_result_warning(&result);
            RestoreTerminal {
                effects: import_result_effects(result),
                warning,
                sidecar: None,
                source_changed: Some(error),
            }
        }
        RunningWorkerResult::Import(Ok(
            crate::sidecar_import::SidecarImportCompletion::Cancelled { result },
        )) => RestoreTerminal {
            effects: import_result_effects(result),
            warning: Some("サイドカー復元が取り消されました".into()),
            sidecar: None,
            source_changed: None,
        },
        RunningWorkerResult::Import(Err(error)) => RestoreTerminal {
            sidecar: None,
            effects: RestoreEffects::default(),
            source_changed: None,
            warning: Some(error),
        },
        RunningWorkerResult::MarkerClear(
            crate::sidecar_import::MissingMarkerClearCompletion::Current { sidecar, result },
        ) => RestoreTerminal {
            sidecar: Some(sidecar),
            effects: RestoreEffects::default(),
            source_changed: None,
            warning: marker_clear_warning(&result),
        },
        RunningWorkerResult::MarkerClear(
            crate::sidecar_import::MissingMarkerClearCompletion::SourceChanged { error, result },
        ) => RestoreTerminal {
            sidecar: None,
            effects: RestoreEffects::default(),
            source_changed: Some(error),
            warning: marker_clear_warning(&result),
        },
        RunningWorkerResult::MarkerClear(
            crate::sidecar_import::MissingMarkerClearCompletion::Cancelled { .. },
        ) => RestoreTerminal {
            sidecar: None,
            effects: RestoreEffects::default(),
            source_changed: None,
            warning: Some("サイドカーmarker更新が取り消されました".into()),
        },
        RunningWorkerResult::SourceChanged(error) => RestoreTerminal {
            sidecar: None,
            effects: RestoreEffects::default(),
            source_changed: Some(error),
            warning: None,
        },
    }
}

/// Worker-only boundary: even a partial commit must retire the inserted pages.
fn invalidate_imported_previews(
    result: RunningWorkerResult,
    invalidator: Option<&crate::edit_preview_cache::EditPreviewInvalidator>,
) -> RunningWorkerResult {
    use crate::sidecar_import::{ImportFamilyOutcome, SidecarImportCompletion};
    let report = match &result {
        RunningWorkerResult::Import(Ok(
            SidecarImportCompletion::Current { result, .. }
            | SidecarImportCompletion::SourceChanged { result, .. }
            | SidecarImportCompletion::Cancelled { result },
        )) => match &result.edits {
            ImportFamilyOutcome::Applied(report) => Some(report),
            _ => None,
        },
        _ => None,
    };
    let Some(report) = report else { return result };
    let delta = &report.delta;
    let mut keys: Vec<_> = delta
        .masked
        .iter()
        .chain(&delta.concealed)
        .chain(&delta.local_adjusted)
        .chain(&delta.cropped)
        .chain(&delta.comic)
        .cloned()
        .collect();
    keys.sort();
    keys.dedup();
    if keys.is_empty() {
        return result;
    }
    let completion = invalidator
        .ok_or_else(|| "編集プレビューを消せませんでした: 編集プレビューDBを開けません".to_string())
        .and_then(|invalidator| invalidator.delete_imported(keys))
        .and_then(|rx| {
            rx.recv().map_err(|_| {
                "編集プレビューキャッシュの消去完了を確認できませんでした".to_string()
            })?
        });
    if let Err(error) = completion {
        crate::logger::log(format!(
            "sidecar import preview invalidation failed: {error}"
        ));
        RunningWorkerResult::Warning(Box::new(result), error)
    } else {
        result
    }
}

fn import_result_effects(result: crate::sidecar_import::SidecarImportResult) -> RestoreEffects {
    let mut effects = RestoreEffects::default();
    if let crate::sidecar_import::ImportFamilyOutcome::Applied(report) = result.edits {
        effects.edits_changed = report.stats.imported_adjust > 0
            || report.stats.imported_mask > 0
            || report.stats.imported_conceal > 0
            || report.stats.imported_local_adjust > 0
            || report.stats.imported_export_crop > 0
            || report.stats.imported_comic > 0;
        effects.comic_changed = report.stats.imported_comic > 0;
        effects.edit_delta = report.delta;
    }
    if let crate::sidecar_import::ImportFamilyOutcome::Applied(report) = result.tags {
        effects.tags_changed = report.imported_items > 0;
        effects.tag_delta = report.imported;
    }
    effects
}

fn append_warning(target: &mut Option<String>, warning: String) {
    match target {
        Some(existing) if !existing.contains(&warning) => {
            existing.push_str("; ");
            existing.push_str(&warning);
        }
        None => *target = Some(warning),
        _ => {}
    }
}

fn import_result_warning(result: &crate::sidecar_import::SidecarImportResult) -> Option<String> {
    if let Some(error) = &result.source_validation_error {
        return Some(error.clone());
    }
    let warning = [
        import_family_warning(&result.edits),
        import_family_warning(&result.tags),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("; ");
    (!warning.is_empty()).then_some(warning)
}

fn import_family_warning<T>(
    outcome: &crate::sidecar_import::ImportFamilyOutcome<T>,
) -> Option<&str> {
    match outcome {
        crate::sidecar_import::ImportFamilyOutcome::Failed(error)
        | crate::sidecar_import::ImportFamilyOutcome::SourceChanged(error) => Some(error.as_str()),
        _ => None,
    }
}

fn marker_clear_warning(
    result: &crate::sidecar_import::MissingMarkerClearResult,
) -> Option<String> {
    let warning = [&result.edits, &result.tags]
        .into_iter()
        .filter_map(|outcome| match outcome {
            crate::sidecar_import::ImportFamilyOutcome::Failed(error)
            | crate::sidecar_import::ImportFamilyOutcome::SourceChanged(error) => {
                Some(error.as_str())
            }
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("; ");
    (!warning.is_empty()).then_some(warning)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn install_hydration_identity_book(app: &mut App, source: PathBuf) {
        app.current_folder = Some(source.clone());
        app.items = vec![GridItem::PdfPage {
            pdf_path: source,
            page_num: 0,
            content_type: None,
        }];
        app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
        app.image_metas = vec![None];
        app.visible_indices = vec![0];
    }

    fn hydration_identity_continuation(app: &App) -> SidecarLoadContinuation {
        let (tx, _rx) = mpsc::channel();
        let now = std::time::Instant::now();
        SidecarLoadContinuation {
            auto_aspect_reset_cause: crate::auto_aspect::AutoAspectResetCause::Reload,
            viewer_adoption: super::ViewerOpenAdoption::ContextContinuation,
            navigation_after_hydration: None,
            audio_art_prune: None,
            first_display_action: FirstDisplayAction::None,
            restore_intent: super::super::StartupListIntent::PreservePresentation,
            auto_aspect_seed: None,
            source_path: app.current_folder.clone().unwrap(),
            source_is_directory: false,
            prepared_subfolder: None,
            prepared_page_edits: None,
            prepared_aggregate: None,
            catalog_existing_keys: HashSet::new(),
            video_items: Vec::new(),
            sli_seq: 0,
            sli_t0: now,
            items_len: app.items.len(),
            detached_physical: false,
            tx,
            cancel: Arc::new(AtomicBool::new(false)),
            restore_started_at: now,
        }
    }

    fn hydration_request_with_book_id(app: &App) -> u64 {
        let common = &app.sidecar_restore.as_ref().unwrap().common;
        assert_eq!(
            common.request_id,
            common.book_restore.as_ref().unwrap().open_id_for_test(),
            "hydration and its book restore must share one allocated identity"
        );
        common.request_id
    }

    fn cancel_hydration_identity_request(app: &mut App) {
        let cancel = Arc::clone(
            app.sidecar_restore
                .as_ref()
                .unwrap()
                .common
                .continuation
                .cancel(),
        );
        assert!(
            app.sidecar_restore
                .as_mut()
                .unwrap()
                .common
                .discard_target()
        );
        assert!(cancel.load(Ordering::Relaxed));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while let Some(state) = app.sidecar_restore.take() {
            app.poll_discarded_sidecar_restore(&egui::Context::default(), state);
            assert!(
                std::time::Instant::now() < deadline,
                "cancel did not settle"
            );
            std::thread::yield_now();
        }
    }

    #[test]
    fn egui037_continuation_hydration_ids_survive_cancel_restart_and_index_only_replacement() {
        let mut app = crate::app::setup_app_for_test();
        app.frame_counter = 13;
        app.input_seq = 29;
        let first_source = app.tmp.path().join("identity-first.pdf");
        install_hydration_identity_book(&mut app, first_source);
        let continuation = hydration_identity_continuation(&app);
        assert!(app.begin_sidecar_restore(continuation, false).is_ok());
        let first = hydration_request_with_book_id(&app);
        let rejected = hydration_identity_continuation(&app);
        assert!(app.begin_sidecar_restore(rejected, false).is_err());
        assert_eq!(app.sidecar_restore_request_seq, first);
        cancel_hydration_identity_request(&mut app);

        let continuation = hydration_identity_continuation(&app);
        assert!(app.begin_sidecar_restore(continuation, false).is_ok());
        let restarted = hydration_request_with_book_id(&app);
        assert_eq!(restarted, first + 1);
        cancel_hydration_identity_request(&mut app);

        let second_source = app.tmp.path().join("identity-second.pdf");
        install_hydration_identity_book(&mut app, second_source);
        app.prepare_current_listing_page_identity_index(Default::default(), None);
        let index_only = hydration_request_with_book_id(&app);
        assert_eq!(index_only, restarted + 1);
        let superseded_cancel = Arc::clone(
            app.sidecar_restore
                .as_ref()
                .unwrap()
                .common
                .continuation
                .cancel(),
        );
        app.items_generation += 1;
        app.prepare_current_listing_page_identity_index(Default::default(), None);
        assert!(superseded_cancel.load(Ordering::Relaxed));
        let replacement = app.sidecar_restore.as_ref().unwrap().common.request_id;
        assert_eq!(replacement, index_only + 1);
        assert!(
            app.sidecar_restore
                .as_ref()
                .unwrap()
                .common
                .book_restore
                .is_none()
        );
        cancel_hydration_identity_request(&mut app);

        app.prepare_current_listing_page_identity_index(Default::default(), None);
        let index_restarted = app.sidecar_restore.as_ref().unwrap().common.request_id;
        assert_eq!(index_restarted, replacement + 1);
        cancel_hydration_identity_request(&mut app);

        let continuation = hydration_identity_continuation(&app);
        assert!(app.begin_sidecar_restore(continuation, false).is_ok());
        assert_eq!(hydration_request_with_book_id(&app), index_restarted + 1);
        cancel_hydration_identity_request(&mut app);
        assert_eq!((app.frame_counter, app.input_seq), (13, 29));
    }

    #[test]
    #[cfg(windows)]
    fn egui037_continuation_hydration_ids_do_not_reset_across_context_mounts() {
        let mut app = crate::app::setup_app_for_test();
        app.frame_counter = 13;
        app.input_seq = 29;
        let main_source = app.tmp.path().join("identity-main.pdf");
        let detached_source = app.tmp.path().join("identity-detached.pdf");
        install_hydration_identity_book(&mut app, main_source);
        let detached = app.build_active_context_for_test(
            Some(837),
            super::super::DetachedSource::Book,
            |owner| install_hydration_identity_book(owner, detached_source),
        );
        let continuation = hydration_identity_continuation(&app);
        assert!(app.begin_sidecar_restore(continuation, false).is_ok());
        let first = hydration_request_with_book_id(&app);
        cancel_hydration_identity_request(&mut app);
        let mounted = app
            .with_viewer_context(detached, |owner| {
                owner.prepare_current_listing_page_identity_index(Default::default(), None);
                let id = hydration_request_with_book_id(owner);
                assert_eq!(id, first + 1);
                cancel_hydration_identity_request(owner);
                id
            })
            .unwrap();
        assert_eq!(app.sidecar_restore_request_seq, mounted);
        let continuation = hydration_identity_continuation(&app);
        assert!(app.begin_sidecar_restore(continuation, false).is_ok());
        assert_eq!(hydration_request_with_book_id(&app), mounted + 1);
        cancel_hydration_identity_request(&mut app);
        assert_eq!((app.frame_counter, app.input_seq), (13, 29));
    }

    #[test]
    fn egui037_continuation_hydration_sequence_exhaustion_never_reuses_an_id() {
        let mut app = crate::app::setup_app_for_test();
        app.sidecar_restore_request_seq = u64::MAX - 1;
        assert_eq!(app.next_sidecar_restore_request_id(), u64::MAX);
        for _ in 0..2 {
            assert!(
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    app.next_sidecar_restore_request_id()
                }))
                .is_err()
            );
            assert_eq!(app.sidecar_restore_request_seq, u64::MAX);
            assert!(app.sidecar_restore.is_none());
        }
    }

    #[test]
    fn phase_presentation_names_the_actual_restore_step() {
        let cases = [
            (PhaseName::Checking, "保存されている設定を確認中"),
            (PhaseName::Quiescing, "保存中の設定を確定中"),
            (PhaseName::Running, "サイドカーから設定を復元中"),
            (PhaseName::CacheRefreshing, "保存されている設定を再確認中"),
            (PhaseName::Resuming, "表示を準備中"),
        ];
        for (phase, expected_heading) in cases {
            let presentation = presentation_for_phase(phase);
            assert_eq!(presentation.heading, expected_heading);
            assert!(!presentation.detail.is_empty());
            assert_eq!(
                presentation.heading.contains("復元中"),
                phase == PhaseName::Running,
                "復元中と表示できるのはDB importを実行するphaseだけ"
            );
        }
    }

    fn empty_edit_rollup() -> EditRollupSnapshot {
        EditRollupSnapshot {
            adjusted: Default::default(),
            local_adjusted: Default::default(),
            masked: Default::default(),
            concealed: Default::default(),
            comic: Default::default(),
            rotated: Default::default(),
            cropped: Default::default(),
        }
    }

    fn discarded_restore_state(folder: PathBuf) -> SidecarRestoreState {
        SidecarRestoreState {
            checking_relay: None,
            common: Common {
                modal_observation: SidecarModalObservation::default(),
                request_id: 1,
                started_at: std::time::Instant::now(),
                target_context: ViewerContextId::for_test(1),
                items_generation: 1,
                folder: folder.clone(),
                data_dir: folder.clone(),
                families: crate::sidecar_import::ImportFamilies {
                    edits: true,
                    tags: true,
                },
                tag_item_keys: Vec::new(),
                source_path: Some(folder),
                continuation: ContinuationOwner::Discarded {
                    cancel: Arc::new(AtomicBool::new(false)),
                },
                deferred_fullscreen: None,
                favorite_failures: Vec::new(),
                warning: None,
                source_change_reprobe: false,
                book_restore: None,
                clear_sidecar_cache_after_flush: false,
                effects: RestoreEffects::default(),
            },
            phase: Phase::Resuming,
        }
    }

    #[test]
    fn product_settings_keep_sidecar_restore_enabled_by_default() {
        let settings = crate::settings::Settings::default();

        assert!(settings.sidecar_backup_enabled);
        assert!(!settings.tag_sidecar_backup_enabled);
    }

    #[test]
    fn modal_grace_delays_only_presentation_while_the_target_gate_is_active() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("book");
        app.activate_sidecar_restore_modal_for_test(folder);
        let started_at = app.sidecar_restore.as_ref().unwrap().common.started_at;

        assert!(app.sidecar_restore_blocks_projected_context());
        assert_eq!(
            app.sidecar_restore
                .as_ref()
                .unwrap()
                .modal_delay_remaining(started_at),
            SIDECAR_RESTORE_MODAL_GRACE
        );
        assert_eq!(
            SIDECAR_RESTORE_MODAL_GRACE,
            std::time::Duration::from_millis(500)
        );
        assert_eq!(
            app.sidecar_restore.as_ref().unwrap().modal_delay_remaining(
                started_at + SIDECAR_RESTORE_MODAL_GRACE - std::time::Duration::from_millis(1)
            ),
            std::time::Duration::from_millis(1)
        );
        assert_eq!(
            app.sidecar_restore
                .as_ref()
                .unwrap()
                .modal_delay_remaining(started_at + SIDECAR_RESTORE_MODAL_GRACE),
            std::time::Duration::ZERO
        );

        let ctx = egui::Context::default();
        let deadline = started_at + SIDECAR_RESTORE_MODAL_GRACE;
        let early = ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.show_sidecar_restore_dialog_at(ctx, deadline - std::time::Duration::from_millis(1));
        });
        assert!(
            early.shapes.is_empty(),
            "presentation alone must stay hidden during the grace"
        );
        assert!(
            early.viewport_output[&egui::ViewportId::ROOT].repaint_delay
                <= std::time::Duration::from_millis(1)
        );

        let sizing = ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.show_sidecar_restore_dialog_at(ctx, deadline);
        });
        assert!(
            !sizing.shapes.is_empty(),
            "the deadline must start the Modal's sizing pass"
        );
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
                .any(|shape| !matches!(shape.shape, egui::Shape::Noop)),
            "an active restore must draw its progress modal after the grace"
        );
        assert!(app.sidecar_restore_blocks_projected_context());
        early.drop_without_applying_deltas();
        sizing.drop_without_applying_deltas();
        visible.drop_without_applying_deltas();
    }

    #[test]
    fn sidecar_modal_child_helper_draw_keeps_observation_unseen() {
        let capture = ModalPerfCapture::new();
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("child-modal");
        app.activate_sidecar_restore_modal_for_test(folder);
        let state = app.sidecar_restore.as_ref().unwrap();
        let deadline = state.common.started_at + SIDECAR_RESTORE_MODAL_GRACE;
        let ctx = egui::Context::default();
        let child = egui::ViewportId::from_hash_of("sidecar modal child");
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
                app.show_sidecar_restore_dialog_at(ctx, deadline);
                assert!(state.common.modal_observation.is_unseen());
                assert!(app.sidecar_restore_blocks_projected_context());
            });
            visible |= output
                .shapes
                .iter()
                .any(|shape| !matches!(shape.shape, egui::Shape::Noop));
            output.drop_without_applying_deltas();
        }
        assert!(visible, "child presentation must still draw after sizing");
        // A later root confirmation cannot interpret a child's paint using root discard state.
        for discard in [false, true] {
            ctx.run_pass(Default::default(), |ctx| {
                if discard {
                    ctx.request_discard("root layout after child draw");
                }
                state.confirm_modal_paint(ctx);
                assert!(state.common.modal_observation.is_unseen());
            })
            .drop_without_applying_deltas();
        }
        assert!(capture.events().is_empty());
    }

    #[test]
    fn sidecar_modal_observation_confirms_once_per_request_after_ui_discard() {
        for source in ["sidecar_restore", "spread_shift_retained_readoption"] {
            let capture = ModalPerfCapture::new();
            let ctx = egui::Context::default();
            ctx.options_mut(|options| options.max_passes = 2.try_into().unwrap());
            let observation = SidecarModalObservation::default();
            let started = std::time::Instant::now();
            ctx.run_pass(Default::default(), |ctx| {
                let phase = if ctx.current_pass_index() == 0 {
                    "Quiescing"
                } else {
                    "Checking"
                };
                observation.offer_paint(started, source, phase, 1, 7);
                assert!(capture.events().is_empty());
                if ctx.current_pass_index() == 0 {
                    ctx.request_discard("UI layout after Modal");
                }
                observation.confirm_paint(ctx);
            })
            .drop_without_applying_deltas();
            assert_eq!(capture.events().len(), 1);
            assert_eq!(capture.events()[0]["phase"], "Checking");
            assert_eq!(capture.events()[0]["source"], source);
            ctx.run_pass(Default::default(), |ctx| {
                observation.offer_paint(started, source, "Running", 1, 7);
                observation.confirm_paint(ctx);
                observation.confirm_paint(ctx);
            })
            .drop_without_applying_deltas();
            observation.record_import(7, started);
            assert_eq!(capture.events().len(), 2);
            assert_eq!(capture.events()[1]["modal_shown"], true);
            let next = SidecarModalObservation::default();
            ctx.run_pass(Default::default(), |ctx| {
                next.offer_paint(started, source, "Checking", 2, 8);
                next.confirm_paint(ctx);
            })
            .drop_without_applying_deltas();
            assert_eq!(capture.events().len(), 3);
            assert_eq!(capture.events()[2]["request_id"], 2);
        }
    }

    #[test]
    fn sidecar_modal_observation_disabled_keeps_unseen() {
        assert!(!modal_perf_enabled());
        let observation = SidecarModalObservation::default();
        let ctx = egui::Context::default();
        ctx.run_pass(Default::default(), |ctx| {
            observation.offer_paint(
                std::time::Instant::now(),
                "sidecar_restore",
                "Checking",
                1,
                0,
            );
            observation.confirm_paint(ctx);
            observation.record_import(0, std::time::Instant::now());
        })
        .drop_without_applying_deltas();
        assert!(matches!(
            observation.record.get(),
            ModalObservationState::Unseen
        ));
    }

    #[test]
    fn sidecar_modal_completion_reports_ui_discard_before_poll() {
        // A discard request ignored at the pass limit still counts as visible.
        for (discard, max_passes) in [(false, 2), (true, 2), (true, 1)] {
            let capture = ModalPerfCapture::new();
            let ctx = egui::Context::default();
            warm_modal_for_test(&ctx);
            ctx.options_mut(|options| options.max_passes = max_passes.try_into().unwrap());
            let mut app = crate::app::setup_app_for_test();
            let folder = app.tmp.path().join("accepted-modal");
            std::fs::create_dir_all(&folder).unwrap();
            app.current_folder = Some(folder.clone());
            let _receiver = app.activate_live_sidecar_restore_for_test(folder);
            let deadline = app.sidecar_restore.as_ref().unwrap().common.started_at
                + SIDECAR_RESTORE_MODAL_GRACE;
            let shown = !discard || max_passes == 1;
            let output = ctx.run_pass(Default::default(), |ctx| {
                if app.sidecar_restore.is_some() {
                    app.show_sidecar_restore_dialog_at(ctx, deadline);
                    assert!(
                        app.sidecar_restore
                            .as_ref()
                            .unwrap()
                            .common
                            .modal_observation
                            .has_candidate()
                    );
                    assert!(capture.events().is_empty());
                    if discard {
                        ctx.request_discard("UI layout after Modal");
                    }
                    app.post_render_sidecar_restore(ctx);
                    assert!(
                        app.sidecar_restore.is_none(),
                        "the real continuation must finish in this pass"
                    );
                    let events = capture.events();
                    assert_eq!(
                        events.len(),
                        1 + usize::from(shown),
                        "events are emitted synchronously at the original tail"
                    );
                    assert_eq!(events.last().unwrap()["kind"], "sli_sidecar_import");
                    assert_eq!(events.last().unwrap()["modal_shown"], shown);
                }
            });
            let events = capture.events();
            assert_eq!(
                events
                    .iter()
                    .filter(|event| event["kind"] == "sli_sidecar_modal_shown")
                    .count(),
                usize::from(shown)
            );
            assert_eq!(
                events
                    .iter()
                    .filter(|event| event["kind"] == "sli_sidecar_import")
                    .count(),
                1
            );
            if shown {
                assert!(
                    output
                        .shapes
                        .iter()
                        .any(|shape| !matches!(shape.shape, egui::Shape::Noop))
                );
            } else {
                assert!(
                    output.shapes.is_empty(),
                    "only the second, Modal-free pass is adopted"
                );
            }
            output.drop_without_applying_deltas();
        }
    }

    #[test]
    fn section1339_adoption_precedes_real_sidecar_hydration_and_commits_once() {
        for malformed_sidecar in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            app.active_quick_folder_slot = None;
            app.settings.sidecar_backup_enabled = true;
            app.settings.tag_sidecar_backup_enabled = false;
            app.settings.auto_fullscreen_image_folders = false;
            let parent = app.tmp.path().join("hydration-parent");
            let child = parent.join("child");
            std::fs::create_dir_all(&child).unwrap();
            std::fs::write(child.join("page.jpg"), b"fixture").unwrap();
            if malformed_sidecar {
                std::fs::write(child.join(crate::sidecar::SIDECAR_FILENAME), b"not-json").unwrap();
            }
            app.current_folder = Some(parent.clone());
            app.items = vec![crate::grid_item::GridItem::Folder(child.clone())];
            app.adopt_main_facet_route(super::super::FacetRoute::root(
                super::super::FacetScope::path(&parent),
            ));
            app.settings.facet_filter.exts.insert("jpg".into());
            let navigation = app.capture_main_list_navigation(
                super::super::MainHistoryOperation::Direct(
                    crate::app::DirectNavigationPurpose::Navigation,
                ),
                super::super::MainListSourceProof::Row,
            );
            let destination = app.main_list_destination_entry(
                super::super::FolderNavHistoryTarget::Path(child.clone()),
                navigation.source_location.as_ref(),
                None,
            );
            let now = std::time::Instant::now();
            let scan = super::super::folder_scan::scan_directory_with_convertible_archives(
                &child, true, true, true,
            )
            .unwrap();
            let auto_fullscreen = app.pending_auto_fs_open;
            let display_policy =
                crate::app::external_open::ViewerOpenDisplayPolicy::preferences(&app.settings);
            let prepared = app.prepare_scanned_folder_listing(
                child.clone(),
                scan,
                super::super::FolderListingMetrics {
                    seq: 0,
                    started: now,
                    scan_started: now,
                    pre_scanned: true,
                    path_display: child.display().to_string(),
                },
                super::super::StartupListIntent::ExplicitList,
                super::super::top_level_grid_view::TopLevelGridSurface::Folder,
                auto_fullscreen,
                display_policy,
            );
            let visible = app
                .prepare_visible_install(&child, &prepared.items, None)
                .unwrap();
            let adoption = app
                .prepare_main_list_adoption(navigation, destination.clone())
                .unwrap();
            assert!(app.adopt_main_list_navigation(
                adoption,
                crate::app::MainListContextBoundaryPlan::None,
                |app, _boundary| {
                    app.install_prepared_scanned_folder_listing(
                        prepared,
                        super::super::VisibleInstallAuthority::Ordinary,
                        visible,
                    )
                }
            ));
            assert_eq!(app.current_folder.as_ref(), Some(&child));
            assert_eq!(app.facet_navigation.route(), &destination.route);
            assert!(!app.settings.facet_filter.is_active());
            assert_eq!(app.facet_navigation.saved_frame_count(), 1);
            assert_eq!(
                app.folder_history_back_target(),
                Some(&super::super::FolderNavHistoryTarget::Path(parent))
            );
            assert!(app.sidecar_restore_blocks_projected_context());
            let history = app.folder_nav_history_snapshot();
            let facet = app.facet_navigation.clone();
            let relay = SidecarCheckingRelay::new();
            app.sidecar_restore.as_mut().unwrap().checking_relay = Some(relay.clone());
            let ctx = egui::Context::default();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !relay.captured() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "real hydration worker did not finish"
                );
                app.poll_sidecar_restore(&ctx);
                std::thread::yield_now();
            }
            assert!(app.sidecar_restore_blocks_projected_context());
            assert_eq!(app.facet_navigation, facet);
            assert_eq!(app.folder_nav_back_stack, history.back_stack);
            relay.release();
            while app.sidecar_restore.is_some() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "hydration did not resume"
                );
                app.poll_sidecar_restore(&ctx);
                std::thread::yield_now();
            }
            assert_eq!(app.facet_navigation, facet);
            assert_eq!(app.folder_nav_back_stack, history.back_stack);
            assert_eq!(app.folder_nav_forward_stack, history.forward_stack);
            assert_eq!(app.settings.last_folder.as_ref(), Some(&child));
            assert_eq!(app.items.len(), 1);
            assert_eq!(app.visible_indices, vec![0]);
        }
    }

    #[test]
    fn visibility_index_only_does_not_consume_list_adoption_intent() {
        let mut app = crate::app::setup_app_for_test();
        app.current_folder = None;
        app.prepare_current_listing_page_identity_index(Default::default(), None);
        assert!(app.sidecar_restore_active());
        assert!(!app.sidecar_restore_list_adoption_blocked());
        assert!(!app.defer_startup_list_adoption(&super::super::StartupListIntent::ExplicitList));
        app.sidecar_restore.take();
        let folder = app.tmp.path().to_path_buf();
        app.activate_live_sidecar_restore_for_test(folder);
        assert!(app.sidecar_restore_list_adoption_blocked());
        assert!(app.defer_startup_list_adoption(&super::super::StartupListIntent::ExplicitList));
        let ContinuationOwner::Live(continuation) =
            &app.sidecar_restore.as_ref().unwrap().common.continuation
        else {
            panic!("live owner")
        };
        assert!(matches!(
            continuation.restore_intent,
            super::super::StartupListIntent::ExplicitList
        ));
        app.sidecar_restore
            .as_mut()
            .unwrap()
            .common
            .discard_target();
        assert!(app.sidecar_restore_list_adoption_blocked());
    }

    #[test]
    fn visibility_current_listing_supersedes_only_stale_same_context_index_owner() {
        let mut app = crate::app::setup_app_for_test();
        app.current_folder = None;
        app.items = vec![GridItem::Image("a.jpg".into())];
        app.prepare_current_listing_page_identity_index(Default::default(), None);
        let first_cancel = Arc::clone(
            app.sidecar_restore
                .as_ref()
                .unwrap()
                .common
                .continuation
                .cancel(),
        );
        app.items_generation = app.items_generation.wrapping_add(1);
        app.items = vec![GridItem::Image("b.jpg".into())];
        let mut policy = crate::file_type_visibility::FileTypeVisibility::default();
        policy.excluded_extensions.insert("png".into());
        app.prepare_current_listing_page_identity_index(policy.clone(), None);
        assert!(first_cancel.load(Ordering::Relaxed));
        let second_cancel = Arc::clone(
            app.sidecar_restore
                .as_ref()
                .unwrap()
                .common
                .continuation
                .cancel(),
        );
        app.prepare_current_listing_page_identity_index(Default::default(), None);
        assert!(Arc::ptr_eq(
            &second_cancel,
            app.sidecar_restore
                .as_ref()
                .unwrap()
                .common
                .continuation
                .cancel()
        ));
        assert!(!second_cancel.load(Ordering::Relaxed));
        let started = std::time::Instant::now();
        while app.sidecar_restore_active() {
            assert!(started.elapsed() < std::time::Duration::from_secs(10));
            app.poll_sidecar_restore(&egui::Context::default());
            std::thread::yield_now();
        }
        assert_eq!(app.page_identity_index.policy, policy);
        assert_eq!(
            app.page_identity_index
                .resolve(&crate::book_resume_db::ReadingPosition {
                    page: 9,
                    identity: crate::book_resume_db::PageIdentity::for_item(&app.items[0], None)
                }),
            super::super::file_type_resume::PositionResolution::Restored(0)
        );
    }

    #[test]
    fn visibility_current_listing_worker_accepts_no_source_without_overwriting_snapshot_map() {
        let mut app = crate::app::setup_app_for_test();
        let row = GridItem::Image(app.tmp.path().join("map.jpg"));
        app.current_folder = None;
        app.items = vec![row.clone()];
        app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
        app.image_metas = vec![None];
        app.visible_indices = vec![0];
        let mut policy = crate::file_type_visibility::FileTypeVisibility::default();
        policy.excluded_extensions.insert("png".into());
        // Snapshot maps are an independent return/list owner, not the current ZIP/search map.
        app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::GlobalSearch {
            query: "map".into(),
        });
        while app.sidecar_restore_active() {
            app.poll_sidecar_restore(&egui::Context::default());
            std::thread::yield_now();
        }
        let saved = Arc::clone(&app.snapshot.as_ref().unwrap().list_view_page_identity_index);
        app.prepare_current_listing_page_identity_index(policy.clone(), None);
        let started = std::time::Instant::now();
        while app.sidecar_restore_active() {
            assert!(started.elapsed() < std::time::Duration::from_secs(10));
            app.poll_sidecar_restore(&egui::Context::default());
            std::thread::yield_now();
        }
        assert_eq!(app.page_identity_index.policy, policy);
        assert!(Arc::ptr_eq(
            &saved,
            &app.snapshot.as_ref().unwrap().list_view_page_identity_index
        ));
        assert_eq!(
            app.page_identity_index
                .resolve(&crate::book_resume_db::ReadingPosition {
                    page: 8,
                    identity: crate::book_resume_db::PageIdentity::for_item(&row, None)
                }),
            super::super::file_type_resume::PositionResolution::Restored(0)
        );
    }

    #[test]
    fn visibility_index_disconnect_ends_only_an_existing_viewer_session() {
        for viewer in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let folder = app.tmp.path().to_path_buf();
            let image = folder.join("page.png");
            image::RgbImage::new(1, 1).save(&image).unwrap();
            app.current_folder = Some(folder.clone());
            app.items = vec![GridItem::Image(image)];
            app.thumbnails = vec![crate::grid_item::ThumbnailState::Failed];
            app.image_metas = vec![None];
            app.visible_indices = vec![0];
            if viewer {
                app.fullscreen_idx = Some(0);
                app.capture_fs_nav_holdover(0);
                app.fullscreen_idx = None;
                app.items_generation += 1;
            }
            app.prepare_current_listing_page_identity_index(Default::default(), None);
            let (tx, rx) = mpsc::channel();
            drop(tx);
            app.sidecar_restore.as_mut().unwrap().phase =
                Phase::PreparingPageIndex(PreparingPageIndex {
                    rx,
                    next: PageIndexContinuation::PrepareOnly(PageIndexPublication::CurrentListing),
                });
            let pdf = folder.join("list-only.pdf");
            if viewer {
                assert!(app.defer_sidecar_restore_fullscreen(
                    0,
                    HistoryTrigger::UserChosen,
                    FsOpenMaterialization::Eager,
                    FsPageLoadContract::Sequential,
                ));
            } else {
                app.pdf_password_request =
                    Some(super::super::PdfPasswordRequest::legacy(pdf.clone()));
                app.pdf_password_input = "typed password".into();
            }
            assert_eq!(app.projected_viewer_session_open(), viewer);
            app.spread_popup_open = true;
            app.poll_sidecar_restore(&egui::Context::default());
            assert!(!app.sidecar_restore_active());
            assert!(!app.projected_viewer_session_open());
            if viewer {
                assert!(!app.spread_popup_open, "waiting reader content must close");
                assert!(app.fs_holdover_tex.is_none());
                assert!(!app.fs_nav_is_locked());
            } else {
                assert_eq!(app.pdf_password_dialog_path(), Some(pdf));
                assert_eq!(app.pdf_password_input, "typed password");
            }
        }
    }

    #[test]
    fn visibility_current_listing_disconnect_closes_stale_fullscreen_and_preserves_snapshot_maps() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.detached_viewer_open_images_in_window = false;
        let folder = app.tmp.path().join("failed-current.zip");
        app.current_folder = Some(folder.clone());
        app.items = vec![GridItem::ZipImage {
            zip_path: folder.clone(),
            entry_name: "new/page.jpg".into(),
        }];
        app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
        app.image_metas = vec![None];
        app.visible_indices = vec![0];
        app.book_resume_db
            .as_ref()
            .unwrap()
            .set(&folder, 7)
            .unwrap();
        app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::GlobalSearch {
            query: "failure".into(),
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.sidecar_restore_active() {
            assert!(std::time::Instant::now() < deadline);
            app.poll_sidecar_restore(&egui::Context::default());
            std::thread::yield_now();
        }
        let saved = Arc::clone(&app.snapshot.as_ref().unwrap().saved_page_identity_index);
        let list = Arc::clone(&app.snapshot.as_ref().unwrap().list_view_page_identity_index);
        let mut policy = crate::file_type_visibility::FileTypeVisibility::default();
        policy.excluded_extensions.insert("png".into());
        app.fullscreen_idx = Some(0);
        app.capture_fs_nav_holdover(0);
        assert!(app.fs_nav_is_locked());
        app.prepare_current_listing_page_identity_index(policy.clone(), None);
        let cancel = Arc::clone(
            app.sidecar_restore
                .as_ref()
                .unwrap()
                .common
                .continuation
                .cancel(),
        );
        let (tx, rx) = mpsc::channel();
        drop(tx);
        app.sidecar_restore.as_mut().unwrap().phase =
            Phase::PreparingPageIndex(PreparingPageIndex {
                rx,
                next: PageIndexContinuation::PrepareOnly(PageIndexPublication::CurrentListing),
            });
        assert!(app.defer_sidecar_restore_fullscreen(
            0,
            HistoryTrigger::UserChosen,
            FsOpenMaterialization::Eager,
            FsPageLoadContract::Sequential
        ));
        app.poll_sidecar_restore(&egui::Context::default());
        assert!(cancel.load(Ordering::Relaxed));
        assert!(!app.sidecar_restore_active());
        assert_eq!(app.fullscreen_idx, None);
        assert!(!app.fs_nav_is_locked());
        assert!(app.fs_holdover_tex.is_none());
        assert_eq!(app.page_identity_index.policy, policy);
        assert_eq!(app.book_resume_db.as_ref().unwrap().get(&folder), Some(7));
        assert!(Arc::ptr_eq(
            &saved,
            &app.snapshot.as_ref().unwrap().saved_page_identity_index
        ));
        assert!(Arc::ptr_eq(
            &list,
            &app.snapshot.as_ref().unwrap().list_view_page_identity_index
        ));
        app.poll_sidecar_restore(&egui::Context::default());
        assert_eq!(app.fullscreen_idx, None);
    }

    #[test]
    fn visibility_snapshot_index_only_preserves_exact_deferred_open_without_hydration() {
        for completed in [true, false] {
            let mut app = crate::app::setup_app_for_test();
            app.settings.detached_viewer_open_images_in_window = false;
            let folder = app.tmp.path().join("snapshot-index");
            std::fs::create_dir_all(&folder).unwrap();
            let image = folder.join("3.jpg");
            image::RgbImage::from_pixel(2, 2, image::Rgb([1, 2, 3]))
                .save(&image)
                .unwrap();
            app.current_folder = Some(folder.clone());
            app.items = vec![GridItem::Image(image)];
            app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
            app.image_metas = vec![Some((0, 0))];
            app.visible_indices = vec![0];
            app.activate_sidecar_restore_modal_for_test(folder);
            let (tx, rx) = mpsc::channel();
            let state = app.sidecar_restore.as_mut().unwrap();
            state.common.continuation = ContinuationOwner::IndexOnly {
                cancel: Arc::new(AtomicBool::new(false)),
                after_prepare: IndexOnlyAfterPrepare::None,
            };
            state.phase = Phase::PreparingPageIndex(PreparingPageIndex {
                rx,
                next: PageIndexContinuation::PrepareOnly(PageIndexPublication::SnapshotListView),
            });
            assert!(app.defer_sidecar_restore_fullscreen(
                0,
                HistoryTrigger::UserChosen,
                FsOpenMaterialization::Eager,
                FsPageLoadContract::Sequential
            ));
            if completed {
                tx.send(
                    super::super::file_type_resume::PreparedPageIdentityIndex::prepare(
                        &app.items,
                        None,
                        Default::default(),
                    ),
                )
                .unwrap();
            }
            drop(tx);
            app.poll_sidecar_restore(&egui::Context::default());
            assert!(!app.sidecar_restore_active());
            assert_eq!(app.fullscreen_idx, completed.then_some(0));
            assert!(
                app.sidecars.is_empty(),
                "index-only completion never imports sidecars"
            );
        }
    }

    #[test]
    #[cfg(windows)]
    fn visibility_live_page_index_disconnect_cancels_display_without_substitution() {
        for (detached, warm_pdf) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut app = crate::app::setup_app_for_test();
            app.settings.detached_viewer_open_images_in_window = false;
            app.settings.book_open_resume = crate::settings::ResumeMode::Resume;
            app.settings
                .file_type_visibility
                .excluded_extensions
                .insert("png".into());
            let main = app.tmp.path().join("main");
            let folder = app.tmp.path().join(if warm_pdf {
                "failed-index-book.pdf"
            } else {
                "failed-index-book"
            });
            std::fs::create_dir_all(&main).unwrap();
            if warm_pdf {
                std::fs::write(&folder, b"PDF fixture").unwrap();
            } else {
                std::fs::create_dir_all(&folder).unwrap();
            }
            let page = folder.join("first.jpg");
            let item = if warm_pdf {
                GridItem::PdfPage {
                    pdf_path: folder.clone(),
                    page_num: 0,
                    content_type: None,
                }
            } else {
                GridItem::Image(page.clone())
            };
            app.current_folder = Some(main.clone());
            app.items = vec![GridItem::Image(main.join("main.jpg"))];
            app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
            app.image_metas = vec![None];
            app.visible_indices = vec![0];
            let main_rows = app.items.clone();
            let main_generation = app.items_generation;
            let main_index = Arc::clone(&app.page_identity_index);
            app.book_resume_db
                .as_ref()
                .unwrap()
                .set(&folder, 0)
                .unwrap();
            let target = if detached {
                app.build_active_context_for_test(
                    Some(871),
                    crate::app::DetachedSource::Book,
                    |_| {},
                )
            } else {
                app.viewer_context_main()
            };
            let (cancel, previous_index) = app
                .with_viewer_context(target, |owner| {
                    owner.current_folder = Some(folder.clone());
                    owner.items = vec![item.clone()];
                    owner.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
                    owner.image_metas = vec![None];
                    owner.visible_indices = vec![0];
                    let previous = Arc::clone(&owner.page_identity_index);
                    let _thumb_rx = owner.activate_live_sidecar_restore_for_test(folder.clone());
                    let ContinuationOwner::Live(continuation) =
                        &mut owner.sidecar_restore.as_mut().unwrap().common.continuation
                    else {
                        panic!("live fixture")
                    };
                    continuation.detached_physical = detached;
                    continuation.first_display_action = if warm_pdf {
                        FirstDisplayAction::WarmPdf
                    } else {
                        FirstDisplayAction::AutoFullscreenFolder
                    };
                    continuation.navigation_after_hydration =
                        Some(crate::app::MainListAfterHydration::RequiredFullscreen {
                            viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
                            target: crate::snapshot::SnapshotTarget::Fs(page.clone()),
                            history_trigger: HistoryTrigger::UserChosen,
                        });
                    let cancel = Arc::clone(&continuation.cancel);
                    let (tx, rx) = mpsc::channel();
                    drop(tx);
                    owner.sidecar_restore.as_mut().unwrap().phase =
                        Phase::PreparingPageIndex(PreparingPageIndex {
                            rx,
                            next: PageIndexContinuation::ResumeDisplay,
                        });
                    assert!(owner.defer_sidecar_restore_fullscreen(
                        0,
                        HistoryTrigger::UserChosen,
                        FsOpenMaterialization::Eager,
                        FsPageLoadContract::Sequential
                    ));
                    owner.fs_nav_after_pdf_enumerate = Some(crate::app::DeferredFsReopen {
                        viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
                        history_trigger: HistoryTrigger::UserChosen,
                        resume_slideshow: false,
                        target: crate::app::DeferredFsTarget::First(
                            crate::app::ArchiveBookEntry::Activation,
                        ),
                        position: (true).into(),
                        from_explicit_open: true,
                        preserve_after_password_prompt: false,
                    });
                    owner.capture_fs_nav_holdover(0);
                    assert!(owner.fs_nav_is_locked());
                    if warm_pdf {
                        owner.pdf_enumerate_pending = Some(Box::new((
                            folder.clone(),
                            None,
                            crate::pdf_loader::completed_enumerate_result_handle(
                                &folder,
                                Ok(crate::pdf_loader::PdfEnumerateResult {
                                    pages: vec![crate::pdf_loader::PdfPageEntry {
                                        page_num: 0,
                                        mtime: 0,
                                        file_size: 0,
                                    }],
                                    direction: None,
                                    stamp: None,
                                }),
                            ),
                            Box::new(crate::app::OpenRequestOwner::Navigation),
                            None,
                            crate::app::PdfOpenPhase::CommittedVerification {
                                placeholder_count: 1,
                            },
                            crate::pdf_loader::LeasedEpubPath::try_new(folder.clone()).unwrap(),
                        )));
                    }
                    (cancel, previous)
                })
                .unwrap();
            app.poll_sidecar_restore(&egui::Context::default());
            assert!(!app.sidecar_restore_active());
            assert!(cancel.load(Ordering::Relaxed));
            app.with_viewer_context(target, |owner| {
                assert!(owner.fullscreen_idx.is_none());
                owner.poll_pdf_enumerate();
                owner.poll_zip_enumerate();
                assert_eq!(owner.items, vec![item.clone()]);
                assert!(
                    owner.fullscreen_idx.is_none(),
                    "late verification cannot substitute a page"
                );
                assert!(owner.pdf_enumerate_pending.is_none());
                assert!(owner.zip_enumerate_pending.is_none());
                assert!(owner.fs_nav_after_pdf_enumerate.is_none());
                assert!(owner.fs_holdover_tex.is_none());
                assert!(!owner.fs_nav_is_locked());
                assert!(Arc::ptr_eq(&owner.page_identity_index, &previous_index));
                assert!(
                    owner
                        .top_level_grid_view
                        .history_navigation_transition()
                        .is_none()
                );
                assert!(!owner.pending_reload);
            })
            .unwrap();
            assert_eq!(app.book_resume_db.as_ref().unwrap().get(&folder), Some(0));
            if detached {
                assert_eq!(
                    app.detached_window_state(871),
                    Some(crate::app::DetachedWindowState::Closing)
                );
                assert_eq!(app.items, main_rows);
                assert_eq!(app.items_generation, main_generation);
                assert!(Arc::ptr_eq(&app.page_identity_index, &main_index));
            }
        }
    }

    #[test]
    fn no_sidecar_hydration_prepares_the_projected_resume_index_with_captured_policy() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.sidecar_backup_enabled = false;
        app.settings.tag_sidecar_backup_enabled = false;
        let folder = app.tmp.path().join("identity-no-sidecar");
        std::fs::create_dir_all(&folder).unwrap();
        app.current_folder = Some(folder.clone());
        app.items = vec![
            GridItem::Image(folder.join("1.jpg")),
            GridItem::Image(folder.join("3.jpg")),
        ];
        app.settings
            .file_type_visibility
            .excluded_extensions
            .insert("png".to_owned());
        let expected_policy = app.settings.file_type_visibility.clone();
        let (tx, _rx) = mpsc::channel();
        let now = std::time::Instant::now();
        let continuation = SidecarLoadContinuation {
            auto_aspect_reset_cause: crate::auto_aspect::AutoAspectResetCause::Reload,
            viewer_adoption: super::ViewerOpenAdoption::ContextContinuation,
            navigation_after_hydration: None,
            audio_art_prune: None,
            first_display_action: FirstDisplayAction::None,
            restore_intent: crate::app::StartupListIntent::PreservePresentation,
            auto_aspect_seed: None,
            source_path: folder.clone(),
            source_is_directory: true,
            prepared_subfolder: None,
            prepared_page_edits: None,
            prepared_aggregate: None,
            catalog_existing_keys: HashSet::new(),
            video_items: Vec::new(),
            sli_seq: 0,
            sli_t0: now,
            items_len: app.items.len(),
            detached_physical: false,
            tx,
            cancel: Arc::new(AtomicBool::new(false)),
            restore_started_at: now,
        };
        assert!(app.begin_sidecar_restore(continuation, false).is_ok());
        assert!(matches!(
            app.sidecar_restore.as_ref().unwrap().phase,
            Phase::PreparingPageIndex(_)
        ));
        app.settings.file_type_visibility = Default::default();
        let ctx = egui::Context::default();
        let deadline = now + std::time::Duration::from_secs(10);
        while app.sidecar_restore.is_some() {
            app.poll_sidecar_restore(&ctx);
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(app.page_identity_index.policy, expected_policy);
        let position = crate::book_resume_db::ReadingPosition {
            page: 1,
            identity: crate::book_resume_db::PageIdentity::for_item(
                &GridItem::Image(folder.join("2.png")),
                None,
            ),
        };
        assert_eq!(
            app.page_identity_index.resolve(&position),
            crate::app::file_type_resume::PositionResolution::HiddenIdentity
        );
        assert!(
            app.sidecars.is_empty(),
            "identity-only preparation must not probe or initialize sidecars"
        );
    }

    #[test]
    fn fast_current_terminal_finishes_inside_the_modal_grace_and_runs_the_tail_once() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.sidecar_backup_enabled = true;
        app.settings.tag_sidecar_backup_enabled = false;
        let folder = app.tmp.path().join("book");
        std::fs::create_dir_all(&folder).unwrap();
        app.current_folder = Some(folder.clone());
        let (thumb_tx, _thumb_rx) = mpsc::channel::<ThumbMsg>();
        let started_at = std::time::Instant::now();
        let continuation = SidecarLoadContinuation {
            auto_aspect_reset_cause: crate::auto_aspect::AutoAspectResetCause::Reload,
            viewer_adoption: super::ViewerOpenAdoption::ContextContinuation,
            first_display_action: FirstDisplayAction::None,
            navigation_after_hydration: None,
            audio_art_prune: None,
            auto_aspect_seed: None,
            source_path: folder.clone(),
            source_is_directory: true,
            prepared_subfolder: None,
            prepared_page_edits: None,
            prepared_aggregate: None,
            catalog_existing_keys: HashSet::new(),
            video_items: Vec::new(),
            sli_seq: 0,
            sli_t0: started_at,
            items_len: 0,
            detached_physical: false,
            tx: thumb_tx,
            cancel: Arc::new(AtomicBool::new(false)),
            restore_started_at: started_at,

            restore_intent: crate::app::StartupListIntent::PreservePresentation,
        };
        assert!(app.begin_sidecar_restore(continuation, false).is_ok());
        assert!(app.sidecar_restore_blocks_projected_context());
        assert_eq!(
            app.sidecar_restore.as_ref().unwrap().modal_delay_remaining(
                started_at + SIDECAR_RESTORE_MODAL_GRACE - std::time::Duration::from_millis(1)
            ),
            std::time::Duration::from_millis(1),
            "a fast Missing/no-marker or synchronized Current terminal must not flash the modal"
        );

        // Current is the terminal used by both Missing/no-marker and synchronized probes.
        // Put that completed probe at the Resuming boundary without bypassing begin's typed owner.
        app.sidecar_restore.as_mut().unwrap().phase = Phase::Resuming;
        let ctx = egui::Context::default();
        app.poll_sidecar_restore(&ctx);
        assert!(app.sidecar_restore.is_none());
        assert_eq!(
            app.settings.last_folder.as_ref(),
            Some(&folder),
            "the owned load tail must run at the fast Current terminal"
        );

        let sentinel = app.tmp.path().join("second-poll-sentinel");
        app.settings.last_folder = Some(sentinel.clone());
        app.poll_sidecar_restore(&ctx);
        assert_eq!(app.settings.last_folder.as_ref(), Some(&sentinel));
    }

    #[test]
    fn checking_publishes_a_proof_only_after_matching_owner_install() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.sidecar_backup_enabled = true;
        app.settings.tag_sidecar_backup_enabled = true;
        let folder = app.tmp.path().join("reuse-book");
        let data = app.tmp.path().join("reuse-data");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        drop(crate::adjustment_db::AdjustmentDb::open_at(&data.join("adjustment.db")).unwrap());
        drop(crate::tags_db::TagsDb::open_at(&data.join("tags.db")).unwrap());
        let mut sidecar = crate::sidecar::SidecarFile::new(folder.clone());
        sidecar.set_tags("page.jpg", ["#saved"]);
        assert!(sidecar.flush_blocking());
        let crate::sidecar::SidecarImportLoad::Loaded(loaded) =
            crate::sidecar::SidecarFile::load_for_import(&folder)
        else {
            panic!("fixture sidecar must load");
        };
        let (_, source) = loaded.into_parts();
        let crate::sidecar::SidecarImportSource::Disk(token) = source else {
            panic!("fixture is a disk source");
        };
        let folder_key = crate::adjustment_db::normalize_path(&folder);
        crate::adjustment_db::AdjustmentDb::open_at(&data.join("adjustment.db"))
            .unwrap()
            .sidecar_sync_upsert(&folder_key, token.sync_marker())
            .unwrap();
        crate::tags_db::TagsDb::open_at(&data.join("tags.db"))
            .unwrap()
            .sidecar_sync_upsert(&folder_key, token.sync_marker())
            .unwrap();

        app.current_folder = Some(folder.clone());
        let (tx, _rx) = mpsc::channel::<ThumbMsg>();
        let now = std::time::Instant::now();
        assert!(
            app.begin_sidecar_restore(
                SidecarLoadContinuation {
                    auto_aspect_reset_cause: crate::auto_aspect::AutoAspectResetCause::Reload,
                    viewer_adoption: super::ViewerOpenAdoption::ContextContinuation,
                    first_display_action: FirstDisplayAction::None,
                    navigation_after_hydration: None,
                    audio_art_prune: None,
                    auto_aspect_seed: None,
                    source_path: folder.clone(),
                    source_is_directory: true,
                    prepared_subfolder: None,
                    prepared_page_edits: None,
                    prepared_aggregate: None,
                    catalog_existing_keys: HashSet::new(),
                    video_items: Vec::new(),
                    sli_seq: 0,
                    sli_t0: now,
                    items_len: 0,
                    detached_physical: false,
                    tx,
                    cancel: Arc::new(AtomicBool::new(false)),
                    restore_started_at: now,

                    restore_intent: crate::app::StartupListIntent::PreservePresentation,
                },
                false
            )
            .is_ok()
        );
        let mut state = app.sidecar_restore.take().unwrap();
        state.common.data_dir = data.clone();
        state.phase = app.sidecar_restore_start_checking(&mut state);
        app.sidecar_restore = Some(state);
        let ctx = egui::Context::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            app.poll_sidecar_restore(&ctx);
            if app.sidecar_probe_reuse.candidate(&folder).is_some() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "matching sidecar owner did not publish its proof"
            );
            std::thread::yield_now();
        }
        assert!(app.sidecars.contains_key(&folder));
        let proof = app
            .sidecar_probe_reuse
            .candidate(&folder)
            .expect("matching owner install publishes the proof");
        let warm = crate::sidecar_import::probe_for_restore(
            &folder,
            &data,
            crate::sidecar_import::ImportFamilies::ALL,
            &AtomicBool::new(false),
            Some(&proof),
            true,
        );
        assert!(warm.reuse.reused());
    }

    #[test]
    fn proof_cache_evicts_least_recent_folder_and_keeps_budget_accounting() {
        let root = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        drop(
            crate::adjustment_db::AdjustmentDb::open_at(&data.path().join("adjustment.db"))
                .unwrap(),
        );
        drop(crate::tags_db::TagsDb::open_at(&data.path().join("tags.db")).unwrap());
        let mut cache = SidecarProbeReuseCache::default();
        let mut folders = Vec::new();
        for index in 0..5 {
            let folder = root.path().join(format!("book-{index}"));
            std::fs::create_dir(&folder).unwrap();
            let mut sidecar = crate::sidecar::SidecarFile::new(folder.clone());
            sidecar.set_tags("page.jpg", ["#saved"]);
            assert!(sidecar.flush_blocking());
            let crate::sidecar::SidecarImportLoad::Loaded(loaded) =
                crate::sidecar::SidecarFile::load_for_import(&folder)
            else {
                panic!("fixture sidecar must load");
            };
            let (_, source) = loaded.into_parts();
            let crate::sidecar::SidecarImportSource::Disk(token) = source else {
                panic!("fixture is a disk source");
            };
            let key = crate::adjustment_db::normalize_path(&folder);
            crate::adjustment_db::AdjustmentDb::open_at(&data.path().join("adjustment.db"))
                .unwrap()
                .sidecar_sync_upsert(&key, token.sync_marker())
                .unwrap();
            crate::tags_db::TagsDb::open_at(&data.path().join("tags.db"))
                .unwrap()
                .sidecar_sync_upsert(&key, token.sync_marker())
                .unwrap();
            let checked = crate::sidecar_import::probe_for_restore(
                &folder,
                data.path(),
                crate::sidecar_import::ImportFamilies::ALL,
                &AtomicBool::new(false),
                None,
                true,
            );
            let proof = checked.proof_candidate.expect("small synchronized proof");
            folders.push(folder);
            if index == 4 {
                assert!(cache.candidate(&folders[0]).is_some());
                let touched = cache.candidate(&folders[0]).unwrap();
                assert!(cache.publish(touched).is_empty());
            }
            let retired = cache.publish(proof);
            assert_eq!(retired.len(), usize::from(index == 4));
            assert!(cache.estimated_bytes <= SIDECAR_REUSE_TOTAL_BYTES);
            assert!(cache.entries.len() <= SIDECAR_REUSE_MAX_FOLDERS);
        }
        assert!(cache.candidate(&folders[0]).is_some());
        assert!(cache.candidate(&folders[1]).is_none());

        let order_before_miss: Vec<String> = cache
            .entries
            .iter()
            .map(|proof| proof.folder_key().to_string())
            .collect();
        let other_data = tempfile::tempdir().unwrap();
        drop(
            crate::adjustment_db::AdjustmentDb::open_at(&other_data.path().join("adjustment.db"))
                .unwrap(),
        );
        drop(crate::tags_db::TagsDb::open_at(&other_data.path().join("tags.db")).unwrap());
        let prior = cache
            .candidate(&folders[0])
            .expect("normalized folder slot supplies a worker candidate");
        let mismatched = crate::sidecar_import::probe_for_restore(
            &folders[0],
            other_data.path(),
            crate::sidecar_import::ImportFamilies::ALL,
            &AtomicBool::new(false),
            Some(&prior),
            true,
        );
        assert_eq!(
            mismatched.reuse,
            crate::sidecar_import::SidecarProbeReuseOutcome::Miss(
                crate::sidecar_import::SidecarProbeReuseMissReason::KeyMismatch,
            )
        );
        assert!(matches!(
            mismatched.probe,
            crate::sidecar_import::SidecarImportProbe::ImportRequired { .. }
        ));
        assert_eq!(
            cache
                .entries
                .iter()
                .map(|proof| proof.folder_key().to_string())
                .collect::<Vec<_>>(),
            order_before_miss,
            "a rejected candidate must not be promoted as an LRU hit"
        );
        assert_eq!(cache.remove_folder(&folders[0]).len(), 1);
        assert_eq!(cache.entries.len(), 3);
    }

    #[test]
    fn unadopted_warm_proof_is_preserved_without_lru_publish() {
        use crate::sidecar_import::{SidecarProbeReuseMissReason, SidecarProbeReuseOutcome};

        assert_eq!(
            reuse_proof_apply(SidecarProbeReuseOutcome::Hit, false, true, true, false),
            ReuseProofApply::PreserveExisting,
            "a late cancel keeps the cache-owned proof"
        );
        assert_eq!(
            reuse_proof_apply(SidecarProbeReuseOutcome::Hit, true, true, false, false),
            ReuseProofApply::PreserveExisting,
            "a warm proof stays in place while new proof admission is paused"
        );
        assert_eq!(
            reuse_proof_apply(SidecarProbeReuseOutcome::Hit, true, true, true, false),
            ReuseProofApply::PublishCandidate,
            "only an adopted warm result may publish and promote its proof"
        );
        assert_eq!(
            reuse_proof_apply(
                SidecarProbeReuseOutcome::Miss(SidecarProbeReuseMissReason::NoPriorProof),
                false,
                true,
                true,
                false,
            ),
            ReuseProofApply::EvictExisting,
            "a cold unadopted candidate is never published"
        );
        assert_eq!(
            reuse_proof_apply(SidecarProbeReuseOutcome::Hit, false, true, true, true),
            ReuseProofApply::EvictExisting,
            "warnings or semantic failures evict even a warm proof"
        );
    }

    #[test]
    fn sidecar_folder_uses_captured_source_kind_instead_of_extension() {
        assert_eq!(
            App::sidecar_restore_folder(Path::new("C:/books/photos.zip"), true),
            PathBuf::from("C:/books/photos.zip")
        );
        for container in ["book.zip", "book.pdf", "book.rar"] {
            assert_eq!(
                App::sidecar_restore_folder(Path::new("C:/books").join(container).as_path(), false),
                PathBuf::from("C:/books")
            );
        }
    }

    #[test]
    fn quiescence_barrier_opens_only_after_every_owner_is_settled() {
        assert!(!quiescence_barrier_ready(false, true, false, false));
        assert!(!quiescence_barrier_ready(true, false, false, false));
        assert!(!quiescence_barrier_ready(true, true, true, false));
        assert!(!quiescence_barrier_ready(true, true, false, true));
        assert!(quiescence_barrier_ready(true, true, false, false));
    }

    #[test]
    fn checking_result_waits_for_finished_thread_before_joining_on_ui_poll() {
        let (result_tx, result_rx) = mpsc::channel();
        let (sent_tx, sent_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            result_tx
                .send(CheckingWorkerResult {
                    flush: Err("synthetic flush result".to_string()),
                    probe: None,
                    proof_candidate: None,
                    reuse: crate::sidecar_import::SidecarProbeReuseOutcome::Miss(
                        crate::sidecar_import::SidecarProbeReuseMissReason::Ineligible,
                    ),
                })
                .unwrap();
            sent_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        });
        sent_rx.recv().unwrap();
        let mut checking = Checking {
            reservations: None,
            rx: result_rx,
            handle: Some(handle),
            terminal: None,
        };

        assert!(matches!(
            poll_checking_worker(&mut checking, None),
            CheckingPoll::Pending
        ));
        assert!(checking.handle.is_some());
        assert!(checking.terminal.is_some());

        release_tx.send(()).unwrap();
        while !checking.handle.as_ref().unwrap().is_finished() {
            std::thread::yield_now();
        }
        match poll_checking_worker(&mut checking, None) {
            CheckingPoll::Complete(Ok(result)) => {
                assert_eq!(result.flush.unwrap_err(), "synthetic flush result")
            }
            _ => panic!("finished worker must be joined and resolved exactly once"),
        }
        assert!(checking.handle.is_none());
        assert!(checking.terminal.is_none());
    }

    #[test]
    #[expect(
        deprecated,
        reason = "Exercise retained IME compatibility notifications and cancellation ordering"
    )]
    fn semantic_input_is_discarded_but_release_edges_are_retained() {
        let key = |pressed| egui::Event::Key {
            key: egui::Key::A,
            physical_key: Some(egui::Key::A),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let button = |pressed| egui::Event::PointerButton {
            pos: egui::pos2(1.0, 2.0),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };

        assert!(!sidecar_restore_retains_egui_event(&key(true)));
        assert!(sidecar_restore_retains_egui_event(&key(false)));
        assert!(!sidecar_restore_retains_egui_event(&button(true)));
        assert!(sidecar_restore_retains_egui_event(&button(false)));
        assert!(!sidecar_restore_retains_egui_event(&egui::Event::Copy));
        assert!(!sidecar_restore_retains_egui_event(&egui::Event::Paste(
            "ignored".into()
        )));
        assert!(!sidecar_restore_retains_egui_event(
            &egui::Event::WindowFocused(true)
        ));
        assert!(sidecar_restore_retains_egui_event(
            &egui::Event::PointerGone
        ));
        assert!(!sidecar_restore_retains_egui_event(&egui::Event::Ime(
            egui::ImeEvent::Enabled
        )));
        assert!(!sidecar_restore_retains_egui_event(&egui::Event::Ime(
            egui::ImeEvent::Preedit {
                text: "未確定".into(),
                active_range_chars: None
            }
        )));
        assert!(!sidecar_restore_retains_egui_event(&egui::Event::Ime(
            egui::ImeEvent::Commit("入力しない".into())
        )));
        assert!(sidecar_restore_retains_egui_event(&egui::Event::Ime(
            egui::ImeEvent::Disabled
        )));
    }

    #[test]
    fn restore_modal_and_semantic_gate_belong_only_to_the_target_context() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("book");
        app.sidecar_restore = Some(Box::new(discarded_restore_state(folder.clone())));
        assert!(
            !app.sidecar_restore_blocks_projected_context(),
            "a sibling projection must not inherit the target modal"
        );

        app.activate_sidecar_restore_modal_for_test(folder);
        assert!(app.sidecar_restore_blocks_projected_context());
    }

    #[cfg(windows)]
    #[test]
    fn native_pointer_hold_survives_the_target_restore_input_sanitize() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("book");
        app.activate_sidecar_restore_modal_for_test(folder);
        app.native_video_pointer_down = Some(NativeVideoPointerDown::PlaybackClick {
            fs_idx: 7,
            x: 10,
            y: 20,
            at: std::time::Instant::now(),
        });

        assert!(app.sidecar_restore_blocks_projected_context());
        app.consume_input_during_sidecar_restore(&egui::Context::default());

        assert!(matches!(
            app.native_video_pointer_down,
            Some(NativeVideoPointerDown::PlaybackClick {
                fs_idx: 7,
                x: 10,
                y: 20,
                ..
            })
        ));
    }

    #[cfg(windows)]
    #[test]
    fn passive_modal_blocks_only_the_window_bound_to_the_restore_target() {
        let mut app = crate::app::setup_app_for_test();
        let target = app.build_window_context_for_test(701, |_viewer| {});
        let _sibling = app.build_window_context_for_test(702, |_viewer| {});
        let mut state = discarded_restore_state(app.tmp.path().join("book"));
        state.common.target_context = target;
        app.sidecar_restore = Some(Box::new(state));

        assert!(app.sidecar_restore_blocks_window(701));
        assert!(!app.sidecar_restore_blocks_window(702));
    }

    #[test]
    fn edit_preview_retention_d_edit_import_requires_preview_service() {
        let mut app = crate::app::setup_app_for_test();
        app.edit_preview_cache = None;
        let folder = app.tmp.path().join("book");
        std::fs::create_dir_all(&folder).unwrap();
        let mut state = discarded_restore_state(folder);
        state.common.data_dir = app.tmp.path().to_path_buf();
        state.common.families.tags = false;

        let phase =
            app.sidecar_restore_start_running(&mut state, RequiredAction::Import { edits: true });

        assert!(matches!(phase, Phase::CacheRefreshing(_)));
        assert!(
            state
                .common
                .warning
                .as_deref()
                .is_some_and(|warning| warning.contains("復元を開始しませんでした"))
        );
    }

    #[test]
    fn edit_preview_retention_d_tag_only_import_without_preview_service_starts() {
        let mut app = crate::app::setup_app_for_test();
        app.edit_preview_cache = None;
        let folder = app.tmp.path().join("tag-only");
        std::fs::create_dir_all(&folder).unwrap();
        let mut sidecar = crate::sidecar::SidecarFile::new(folder.clone());
        sidecar.set_tags("page.png", ["#retention"]);
        assert!(sidecar.flush_blocking());
        let mut state = discarded_restore_state(folder);
        state.common.data_dir = app.tmp.path().to_path_buf();
        state.common.families = crate::sidecar_import::ImportFamilies {
            edits: false,
            tags: true,
        };
        state
            .common
            .continuation
            .cancel()
            .store(false, Ordering::Relaxed);
        let phase =
            app.sidecar_restore_start_running(&mut state, RequiredAction::Import { edits: false });
        let Phase::Running(running) = phase else {
            panic!("tag-only import must start")
        };
        let terminal = restore_terminal(
            running
                .rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap(),
        );
        assert!(terminal.warning.is_none(), "{:?}", terminal.warning);
        assert!(terminal.effects.tags_changed);
        assert!(terminal.sidecar.is_some());
    }

    #[test]
    fn viewport_gate_clears_already_derived_pointer_and_scroll_input() {
        let ctx = egui::Context::default();
        let mut raw = egui::RawInput::default();
        raw.events = vec![
            egui::Event::PointerMoved(egui::pos2(10.0, 20.0)),
            egui::Event::PointerButton {
                pos: egui::pos2(10.0, 20.0),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, 24.0),
                modifiers: egui::Modifiers::CTRL,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            },
            egui::Event::Key {
                key: egui::Key::A,
                physical_key: Some(egui::Key::A),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::Key {
                key: egui::Key::B,
                physical_key: Some(egui::Key::B),
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
        ];

        ctx.run_pass(raw, |ctx| {
            assert!(ctx.input(|input| input.pointer.primary_down()));
            let input_options = ctx.options(|options| options.input_options);
            assert_ne!(
                ctx.input(|input| crate::wheel_input::remaining_wheel_delta(input, input_options)),
                egui::Vec2::ZERO
            );
            App::consume_sidecar_restore_viewport_input(ctx);

            ctx.input(|input| {
                assert!(!input.pointer.any_down());
                assert!(input.pointer.latest_pos().is_none());
                assert_eq!(
                    crate::wheel_input::remaining_wheel_delta(input, input_options),
                    egui::Vec2::ZERO
                );
                assert_eq!(input.smooth_scroll_delta, egui::Vec2::ZERO);
                assert!(input.keys_down.is_empty());
                assert_eq!(input.events.len(), 1);
                assert!(matches!(
                    input.events[0],
                    egui::Event::Key {
                        key: egui::Key::B,
                        pressed: false,
                        ..
                    }
                ));
            });
        })
        .drop_without_applying_deltas();
    }

    #[test]
    fn source_changed_terminal_preserves_an_already_committed_edit_effect() {
        let mut report = crate::sidecar_import::EditImportReport::default();
        report.stats.imported_mask = 1;
        let result = crate::sidecar_import::SidecarImportResult {
            edits: crate::sidecar_import::ImportFamilyOutcome::Applied(report),
            tags: crate::sidecar_import::ImportFamilyOutcome::SourceChanged("changed".into()),
            source_validation_error: None,
            prepare_elapsed: std::time::Duration::ZERO,
            commit_elapsed: std::time::Duration::ZERO,
        };
        let terminal = restore_terminal(RunningWorkerResult::Import(Ok(
            crate::sidecar_import::SidecarImportCompletion::SourceChanged {
                error: "changed".into(),
                result,
            },
        )));

        assert!(terminal.sidecar.is_none());
        assert_eq!(terminal.source_changed.as_deref(), Some("changed"));
        assert!(terminal.effects.edits_changed);
        assert!(!terminal.effects.tags_changed);
    }

    #[test]
    fn discarding_a_target_keeps_the_cancel_owner_but_drops_the_continuation() {
        let (tx, _rx) = mpsc::channel::<ThumbMsg>();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut owner = ContinuationOwner::Live(SidecarLoadContinuation {
            auto_aspect_reset_cause: crate::auto_aspect::AutoAspectResetCause::Reload,
            viewer_adoption: super::ViewerOpenAdoption::ContextContinuation,
            first_display_action: FirstDisplayAction::None,
            navigation_after_hydration: None,
            audio_art_prune: None,
            auto_aspect_seed: None,
            source_path: PathBuf::from("C:/book"),
            source_is_directory: true,
            prepared_subfolder: None,
            prepared_page_edits: None,
            prepared_aggregate: None,
            catalog_existing_keys: HashSet::new(),
            video_items: Vec::new(),
            sli_seq: 0,
            sli_t0: std::time::Instant::now(),
            items_len: 0,
            detached_physical: false,
            tx,
            cancel: Arc::clone(&cancel),
            restore_started_at: std::time::Instant::now(),

            restore_intent: crate::app::StartupListIntent::PreservePresentation,
        });

        assert!(owner.discard());
        assert!(cancel.load(Ordering::Relaxed));
        assert!(!owner.discard());
        assert!(owner.take_live().is_none());
    }

    #[test]
    fn slideshow_round_survives_sidecar_delay_and_cannot_outlive_stop_restart() {
        use super::super::book_composition_permission::BookTargetPurpose;
        for index_only in [false, true] {
            for restart in [false, true] {
                let mut app = crate::app::tests::phase_c_support::setup_app();
                let folder = app.tmp.path().join("shuffle-sidecar");
                app.current_folder = Some(folder.clone());
                app.items = (0..4)
                    .map(|idx| GridItem::Image(folder.join(format!("{idx}.jpg"))))
                    .collect();
                app.visible_indices = (0..4).collect();
                app.thumbnails = vec![ThumbnailState::Pending; 4];
                app.image_metas = vec![None; 4];
                app.settings.detached_viewer_open_images_in_window = false;
                app.spread_mode = crate::settings::SpreadMode::Single;
                app.fullscreen_idx = Some(0);
                app.settings.slideshow_order = crate::settings::SlideshowOrder::Random;
                let start = app.fullscreen_idx.unwrap();
                app.begin_slideshow_playback(start);
                let round = app.next_slideshow_round().unwrap();
                let target = app.slideshow_order_for_round(round)[0];
                let expected_order = app.slideshow_order_for_round(round);
                for idx in 0..4 {
                    app.adjustment_page_params
                        .insert(idx, crate::adjustment::AdjustParams::default());
                }
                let _rx = app.activate_live_sidecar_restore_for_test(folder.clone());
                if index_only {
                    app.sidecar_restore.as_mut().unwrap().common.continuation =
                        ContinuationOwner::IndexOnly {
                            cancel: Arc::new(AtomicBool::new(false)),
                            after_prepare: IndexOnlyAfterPrepare::None,
                        };
                }
                let purpose = BookTargetPurpose::FirstInBook(Some(round));
                assert!(!app.defer_book_composition_slideshow_open(target, None, purpose));
                let admission = app
                    .open_fullscreen_with_metadata_boundary_and_adoption_and_landing_with_admission(
                        target,
                        HistoryTrigger::AutoAdvance,
                        FsOpenMaterialization::Eager,
                        FsPageLoadContract::Sequential,
                        None,
                        FsMetadataBoundary::Manual,
                        None,
                        super::super::ViewerOpenAdoption::ContextContinuation,
                        None,
                    );
                assert_eq!(
                    app.sidecar_restore
                        .as_ref()
                        .unwrap()
                        .common
                        .deferred_fullscreen
                        .as_ref()
                        .unwrap()
                        .slideshow_purpose,
                    Some(purpose)
                );
                assert!(!app.finish_qualified_slideshow_round_open(target, admission));
                assert_eq!(
                    app.slideshow_shuffle.as_ref().unwrap().seed,
                    round.from_seed
                );
                let retained_seed = if restart {
                    app.stop_slideshow_playback();
                    let start = app.fullscreen_idx.unwrap();
                    app.begin_slideshow_playback(start);
                    app.slideshow_shuffle.as_ref().unwrap().seed
                } else {
                    round.seed
                };
                app.finish_page_identity_preparation_for_test();
                assert_eq!(app.slideshow_shuffle.as_ref().unwrap().seed, retained_seed);
                if restart {
                    assert_eq!(app.fullscreen_idx, Some(0));
                } else {
                    assert_eq!(app.fullscreen_idx, Some(target));
                    assert_eq!(app.viewer_sequence_order(), expected_order.as_slice());
                }
            }
        }
    }

    #[test]
    fn random_stop_retires_manual_and_auto_sidecar_open_before_restart() {
        for trigger in [HistoryTrigger::UserChosen, HistoryTrigger::AutoAdvance] {
            for index_only in [false, true] {
                let mut app = crate::app::tests::phase_c_support::setup_app();
                let folder = app.tmp.path().join("cancel-shuffle-sidecar");
                app.current_folder = Some(folder.clone());
                app.items = (0..4)
                    .map(|idx| GridItem::Image(folder.join(format!("{idx}.jpg"))))
                    .collect();
                app.visible_indices = (0..4).collect();
                app.thumbnails = vec![ThumbnailState::Pending; 4];
                app.image_metas = vec![None; 4];
                app.fullscreen_idx = Some(0);
                app.settings.slideshow_order = crate::settings::SlideshowOrder::Random;
                app.begin_slideshow_playback(0);
                let _rx = app.activate_live_sidecar_restore_for_test(folder.clone());
                if index_only {
                    app.sidecar_restore.as_mut().unwrap().common.continuation =
                        ContinuationOwner::IndexOnly {
                            cancel: Arc::new(AtomicBool::new(false)),
                            after_prepare: IndexOnlyAfterPrepare::None,
                        };
                }
                assert!(
                    app.defer_sidecar_restore_fullscreen_with_adoption_and_landing(
                        1,
                        trigger,
                        FsOpenMaterialization::Eager,
                        FsPageLoadContract::Sequential,
                        FsMetadataBoundary::Manual,
                        None,
                        super::super::ViewerOpenAdoption::ContextContinuation,
                        None,
                    )
                );
                app.fs_nav_locked_gen = Some(app.items_generation);
                app.stop_slideshow_by_user();
                assert!(
                    app.sidecar_restore
                        .as_ref()
                        .unwrap()
                        .common
                        .deferred_fullscreen
                        .is_none()
                );
                assert_eq!(app.fs_nav_locked_gen, Some(app.items_generation));
                app.begin_slideshow_playback(0);
                app.finish_page_identity_preparation_for_test();
                assert_eq!(app.fullscreen_idx, Some(0));
            }
        }
    }

    #[test]
    fn deferred_fullscreen_preserves_virtual_page_open_contract() {
        let deferred = DeferredFullscreen {
            viewer_adoption: super::ViewerOpenAdoption::ContextContinuation,
            idx: 7,
            trigger: HistoryTrigger::UserChosen,
            item_key: "page-key".into(),
            requested_materialization: FsOpenMaterialization::DeferredPageTurn,
            load_contract: FsPageLoadContract::LatestSeek,
            metadata_boundary: FsMetadataBoundary::Manual,
            resume_notice: None,
            landing: None,
            slideshow_purpose: None,
        };

        assert_eq!(
            deferred.requested_materialization,
            FsOpenMaterialization::DeferredPageTurn
        );
        assert_eq!(deferred.load_contract, FsPageLoadContract::LatestSeek);
    }

    #[test]
    fn resume_notice_survives_live_and_index_only_sidecar_open_continuations() {
        for index_only in [false, true] {
            let mut app = crate::app::tests::phase_c_support::setup_app();
            let folder = app.tmp.path().join("notice-sidecar");
            app.current_folder = Some(folder.clone());
            app.items = vec![GridItem::Image(folder.join("page.jpg"))];
            app.visible_indices = vec![0];
            app.thumbnails = vec![ThumbnailState::Pending];
            app.image_metas = vec![None];
            app.settings.detached_viewer_open_images_in_window = false;
            app.adjustment_page_params
                .insert(0, crate::adjustment::AdjustParams::default());
            let _rx = app.activate_live_sidecar_restore_for_test(folder.clone());
            if index_only {
                app.sidecar_restore.as_mut().unwrap().common.continuation =
                    ContinuationOwner::IndexOnly {
                        cancel: Arc::new(AtomicBool::new(false)),
                        after_prepare: IndexOnlyAfterPrepare::None,
                    };
            }
            let notice = BookResumeNotice {
                label: crate::book_resume_key::BookResumeKey::legacy(&(folder)).display_label(),
                resolution: file_type_resume::PositionResolution::LegacyWithExclusions,
            };
            app.open_fullscreen_with_resume_notice(
                0,
                HistoryTrigger::UserChosen,
                Some(notice.clone()),
            );
            assert_eq!(app.fullscreen_idx, None);
            assert!(app.fs_feedback_toast.is_none());
            assert_eq!(
                app.sidecar_restore
                    .as_ref()
                    .unwrap()
                    .common
                    .deferred_fullscreen
                    .as_ref()
                    .unwrap()
                    .resume_notice,
                Some(notice)
            );
            app.finish_page_identity_preparation_for_test();
            assert_eq!(app.fullscreen_idx, Some(0));
            assert!(
                app.fs_feedback_toast
                    .as_ref()
                    .is_some_and(|toast| toast.0.contains("絞り込み")),
                "final toast: {:?}",
                app.fs_feedback_toast
            );
        }
    }

    #[test]
    fn deferred_fullscreen_wait_requires_exact_context_generation_folder_and_item() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("next-book");
        let page = folder.join("page-001.jpg");
        app.current_folder = Some(folder.clone());
        app.items = vec![GridItem::Image(page.clone())];
        app.items_generation = 17;
        app.activate_sidecar_restore_modal_for_test(folder.clone());

        assert!(
            !app.sidecar_restore_deferred_fullscreen_wait_active(),
            "an ordinary grid restore has no fullscreen continuation"
        );
        assert!(app.defer_sidecar_restore_fullscreen(
            0,
            HistoryTrigger::UserChosen,
            FsOpenMaterialization::Eager,
            FsPageLoadContract::Sequential,
        ));
        assert!(app.sidecar_restore_deferred_fullscreen_wait_active());

        app.items[0] = GridItem::Image(folder.join("replacement.jpg"));
        assert!(!app.sidecar_restore_deferred_fullscreen_wait_active());
        app.items[0] = GridItem::Image(page);
        assert!(app.sidecar_restore_deferred_fullscreen_wait_active());

        app.items_generation += 1;
        assert!(!app.sidecar_restore_deferred_fullscreen_wait_active());
        app.items_generation -= 1;
        app.current_folder = Some(app.tmp.path().join("sibling-book"));
        assert!(!app.sidecar_restore_deferred_fullscreen_wait_active());
        app.current_folder = Some(folder);
        assert!(app.sidecar_restore_deferred_fullscreen_wait_active());

        app.sidecar_restore
            .as_mut()
            .unwrap()
            .common
            .discard_target();
        assert!(!app.sidecar_restore_deferred_fullscreen_wait_active());
    }

    #[test]
    fn visibility_detached_auto_first_display_wait_requires_its_live_exact_owner() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("auto-book");
        app.current_folder = Some(folder.clone());
        app.items = vec![GridItem::Image(folder.join("page.jpg"))];
        let _rx = app.activate_live_sidecar_restore_for_test(folder.clone());
        let ContinuationOwner::Live(continuation) =
            &mut app.sidecar_restore.as_mut().unwrap().common.continuation
        else {
            panic!("live fixture")
        };
        continuation.first_display_action = FirstDisplayAction::AutoFullscreenFolder;
        assert!(app.sidecar_restore_detached_auto_fullscreen_wait_active());
        app.items_generation += 1;
        assert!(!app.sidecar_restore_detached_auto_fullscreen_wait_active());
        app.items_generation -= 1;
        app.current_folder = Some(app.tmp.path().join("other-source"));
        assert!(!app.sidecar_restore_detached_auto_fullscreen_wait_active());
        app.current_folder = Some(folder);
        let context = app.sidecar_restore.as_ref().unwrap().common.target_context;
        app.sidecar_restore.as_mut().unwrap().common.target_context =
            ViewerContextId::for_test(999);
        assert!(!app.sidecar_restore_detached_auto_fullscreen_wait_active());
        app.sidecar_restore.as_mut().unwrap().common.target_context = context;
        let ContinuationOwner::Live(continuation) =
            &mut app.sidecar_restore.as_mut().unwrap().common.continuation
        else {
            panic!("live fixture")
        };
        continuation.detached_physical = false;
        assert!(!app.sidecar_restore_detached_auto_fullscreen_wait_active());
        let ContinuationOwner::Live(continuation) =
            &mut app.sidecar_restore.as_mut().unwrap().common.continuation
        else {
            panic!("live fixture")
        };
        continuation.detached_physical = true;
        let cancel = Arc::clone(&continuation.cancel);
        cancel.store(true, Ordering::Relaxed);
        assert!(!app.sidecar_restore_detached_auto_fullscreen_wait_active());
        cancel.store(false, Ordering::Relaxed);
        app.sidecar_restore
            .as_mut()
            .unwrap()
            .common
            .discard_target();
        assert!(!app.sidecar_restore_detached_auto_fullscreen_wait_active());
    }

    #[test]
    fn section1067_deferred_reopen_hydration_rejection_returns_complete_request() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("deferred-reopen-contract");
        app.current_folder = Some(folder.clone());
        app.items = vec![GridItem::Image(folder.join("page.jpg"))];
        let _rx = app.activate_live_sidecar_restore_for_test(folder.clone());
        app.set_live_sidecar_first_display_for_test(
            FirstDisplayAction::None,
            Some(MainListAfterHydration::RequiredFullscreen {
                target: crate::snapshot::SnapshotTarget::Fs(folder.join("page.jpg")),
                history_trigger: HistoryTrigger::AutoAdvance,
                viewer_adoption: ViewerOpenAdoption::ContextContinuation,
            }),
        );
        let deferred = super::super::DeferredFsReopen {
            viewer_adoption: ViewerOpenAdoption::ContextContinuation,
            history_trigger: HistoryTrigger::UserChosen,
            resume_slideshow: true,
            target: DeferredFsTarget::CollectionNavigation(
                super::super::CollectionArchiveNavigationContinuation {
                    steps: 2,
                    fullscreen: true,
                    resume_slideshow: true,
                    native_toast: true,
                },
            ),
            position: super::super::BookOpenPosition::Last,
            from_explicit_open: false,
            preserve_after_password_prompt: false,
        };
        // Live replaces its prior action, matching the existing DFS contract.
        assert!(
            app.defer_book_landing_after_hydration(
                &deferred.position,
                MainListAfterHydration::DeferredReopen {
                    deferred: deferred.clone(),
                    ctx: egui::Context::default(),
                },
            )
            .is_ok()
        );
        assert_eq!(
            app.sidecar_restore
                .as_ref()
                .unwrap()
                .deferred_reopen_for_test(),
            Some(&deferred)
        );
        app.sidecar_restore
            .as_mut()
            .unwrap()
            .common
            .discard_target();
        // A discarded/index-only owner has no live list tail. The helper returns
        // the whole action to the caller's existing immediate completion path.
        let result = app.defer_book_landing_after_hydration(
            &deferred.position,
            MainListAfterHydration::DeferredReopen {
                deferred: deferred.clone(),
                ctx: egui::Context::default(),
            },
        );
        let Err(MainListAfterHydration::DeferredReopen {
            deferred: returned, ..
        }) = result
        else {
            panic!("unaccepted action must be returned unchanged");
        };
        assert_eq!(returned, deferred);
    }

    #[test]
    fn navigation_fullscreen_hydration_wait_requires_live_exact_continuation() {
        for kind in ["dfs", "required", "deferred"] {
            let mut app = crate::app::setup_app_for_test();
            let folder = app.tmp.path().join("navigation-book");
            app.current_folder = Some(folder.clone());
            app.items = vec![GridItem::Image(folder.join("page.jpg"))];
            let _rx = app.activate_live_sidecar_restore_for_test(folder.clone());
            assert!(!app.sidecar_restore_navigation_fullscreen_wait_active());
            let action = if kind == "deferred" {
                MainListAfterHydration::DeferredReopen {
                    deferred: super::super::DeferredFsReopen {
                        viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
                        history_trigger: HistoryTrigger::UserChosen,
                        resume_slideshow: false,
                        target: DeferredFsTarget::First(crate::app::ArchiveBookEntry::Activation),
                        position: true.into(),
                        from_explicit_open: false,
                        preserve_after_password_prompt: false,
                    },
                    ctx: egui::Context::default(),
                }
            } else if kind == "required" {
                MainListAfterHydration::RequiredFullscreen {
                    viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
                    target: crate::snapshot::SnapshotTarget::Fs(folder.join("page.jpg")),
                    history_trigger: HistoryTrigger::UserChosen,
                }
            } else {
                MainListAfterHydration::Dfs {
                    continuation: super::super::PhysicalHistoryDfsContinuation {
                        target: None,
                        queued_steps: 0,
                        mode: super::super::FolderNavMode::Fullscreen {
                            landing: crate::app::FolderNavLanding::Configured,
                        },
                        history_trigger: HistoryTrigger::UserChosen,
                        restore_video_tile: false,
                        resume_slideshow: false,
                        fullscreen: true,
                    },
                    ctx: egui::Context::default(),
                }
            };
            app.set_live_sidecar_first_display_for_test(FirstDisplayAction::None, Some(action));
            // No holdover sentinel is needed: the accepted action owns fullscreen intent.
            assert!(app.fs_holdover_tex.is_none());
            assert!(app.fs_nav_deferred_reopen_wait_active());
            app.items_generation += 1;
            assert!(!app.fs_nav_deferred_reopen_wait_active());
            app.items_generation -= 1;
            app.current_folder = Some(app.tmp.path().join("other-book"));
            assert!(!app.fs_nav_deferred_reopen_wait_active());
            app.cancel_sidecar_restore_fullscreen_reopen();
            app.current_folder = Some(folder);
            assert!(
                app.fs_nav_deferred_reopen_wait_active(),
                "unrelated source close cannot cancel the owner"
            );
            app.items.push(GridItem::Image(PathBuf::from("extra.jpg")));
            assert!(!app.fs_nav_deferred_reopen_wait_active());
            app.items.pop();
            let common = &mut app.sidecar_restore.as_mut().unwrap().common;
            let context = common.target_context;
            common.target_context = ViewerContextId::for_test(999);
            assert!(!app.fs_nav_deferred_reopen_wait_active());
            app.cancel_sidecar_restore_fullscreen_reopen();
            app.sidecar_restore.as_mut().unwrap().common.target_context = context;
            assert!(
                app.fs_nav_deferred_reopen_wait_active(),
                "a mounted sibling cannot consume the owner"
            );
            let cancel = Arc::clone(
                app.sidecar_restore
                    .as_ref()
                    .unwrap()
                    .common
                    .continuation
                    .cancel(),
            );
            cancel.store(true, Ordering::Relaxed);
            assert!(!app.fs_nav_deferred_reopen_wait_active());
            cancel.store(false, Ordering::Relaxed);
            if kind == "dfs" {
                let ContinuationOwner::Live(continuation) =
                    &mut app.sidecar_restore.as_mut().unwrap().common.continuation
                else {
                    unreachable!()
                };
                let Some(MainListAfterHydration::Dfs { continuation, .. }) =
                    &mut continuation.navigation_after_hydration
                else {
                    unreachable!()
                };
                continuation.fullscreen = false;
                assert!(
                    !app.fs_nav_deferred_reopen_wait_active(),
                    "grid DFS is not a fullscreen wait"
                );
            }
            app.sidecar_restore
                .as_mut()
                .unwrap()
                .common
                .discard_target();
            assert!(!app.fs_nav_deferred_reopen_wait_active());
        }
    }

    #[test]
    #[cfg(windows)]
    fn visibility_deferred_media_target_requires_exact_live_detached_ownership() {
        for failure in [
            "none",
            "path",
            "context",
            "generation",
            "source",
            "item",
            "cancel",
            "scope",
            "discarded",
            "index-only",
        ] {
            let mut app = crate::app::setup_app_for_test();
            let folder = app.tmp.path().join("deferred-media");
            let media = folder.join("target.mp4");
            app.current_folder = Some(folder.clone());
            app.items = vec![GridItem::Video(media.clone())];
            let _rx = app.activate_live_sidecar_restore_for_test(folder);
            assert!(app.defer_sidecar_restore_fullscreen(
                0,
                HistoryTrigger::UserChosen,
                FsOpenMaterialization::Eager,
                FsPageLoadContract::Sequential
            ));
            let requested = if failure == "path" {
                media.with_file_name("other.mp4")
            } else {
                media.clone()
            };
            match failure {
                "context" => {
                    app.sidecar_restore.as_mut().unwrap().common.target_context =
                        ViewerContextId::for_test(999)
                }
                "generation" => app.items_generation += 1,
                "source" => app.current_folder = Some(app.tmp.path().join("other")),
                "item" => app.items[0] = GridItem::Video(media.with_file_name("other.mp4")),
                "cancel" | "scope" => {
                    let ContinuationOwner::Live(continuation) =
                        &mut app.sidecar_restore.as_mut().unwrap().common.continuation
                    else {
                        panic!("live fixture")
                    };
                    if failure == "cancel" {
                        continuation.cancel.store(true, Ordering::Relaxed);
                    } else {
                        continuation.detached_physical = false;
                    }
                }
                "discarded" => {
                    app.sidecar_restore
                        .as_mut()
                        .unwrap()
                        .common
                        .discard_target();
                }
                "index-only" => {
                    app.sidecar_restore.as_mut().unwrap().common.continuation =
                        ContinuationOwner::IndexOnly {
                            cancel: Arc::new(AtomicBool::new(false)),
                            after_prepare: IndexOnlyAfterPrepare::None,
                        }
                }
                _ => {}
            }
            assert_eq!(
                app.sidecar_restore_deferred_media_target(&requested),
                (failure == "none").then_some(0),
                "failure={failure}"
            );
        }
    }

    #[test]
    #[cfg(windows)]
    fn visibility_fresh_bookmark_media_index_failure_preserves_main_and_closes_only_its_published_owner()
     {
        let mut app = crate::app::setup_app_for_test();
        app.settings.sidecar_backup_enabled = false;
        app.settings.tag_sidecar_backup_enabled = false;
        app.settings.fullfeature_media_window = true;
        app.settings.detached_viewer_open_images_in_window = false;
        let folder = app.tmp.path().join("bookmark-media");
        std::fs::create_dir(&folder).unwrap();
        let media = folder.join("target.mp4");
        std::fs::write(&media, []).unwrap();
        app.current_folder = Some(crate::app::bookmark_view_synthetic_path());
        app.items = vec![GridItem::Video(media.clone())];
        app.image_metas = vec![None];
        app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
        app.visible_indices = vec![0];
        app.items_are_bookmark_view = true;
        app.selected = Some(0);
        app.grid_scroll.set_position(125.0);
        app.bookmark_open_request_seq = 1;
        app.bookmark_view_state = Some(crate::app::BookmarkViewState::Opening {
            target: crate::bookmark_browser::BookmarkViewReturnTarget::Media(media.clone()),
            grid: crate::app::BookmarkViewReturnGridState {
                row_keys: vec![(0, 7)],
                selected_key: Some((0, 7)),
                opened_key: Some((0, 7)),
                scroll_offset_y: 125.0,
            },
        });
        app.bookmark_open_pending = Some(Box::new(
            crate::bookmark_browser::PendingBookmarkOpen::Media(
                crate::bookmark_browser::PendingMediaOpen {
                    request_id: crate::bookmark_browser::BookmarkOpenRequestId(1),
                    path: media.clone(),
                    pts_secs: 42.0,
                    started_at: std::time::Instant::now(),
                    last_wait: None,
                },
            ),
        ));
        let main_rows = app.items.clone();
        let main_generation = app.items_generation;
        let main_cancel = Arc::clone(&app.cancel_token);
        let main_index = Arc::clone(&app.page_identity_index);
        let sibling = app.build_window_context_for_test(902, |owner| {
            owner.current_folder = Some(PathBuf::from("sibling"));
            owner.items = vec![GridItem::Image(PathBuf::from("sibling/page.jpg"))];
            owner.selected = Some(0);
            owner.grid_scroll.set_position(77.0);
        });
        let sibling_before = app
            .with_viewer_context(sibling, |owner| {
                (
                    owner.items.clone(),
                    owner.items_generation,
                    Arc::clone(&owner.cancel_token),
                    Arc::clone(&owner.page_identity_index),
                )
            })
            .unwrap();
        let ctx = egui::Context::default();
        assert!(app.open_bookmark_media_in_detached_context(
            &ctx,
            &media,
            folder.clone(),
            true,
            super::super::PhysicalSourceKind::Directory
        ));
        assert!(app.bookmark_view_state.is_none());
        let capture_main = |app: &App| {
            (
                app.items.clone(),
                app.visible_indices.clone(),
                app.items_generation,
                app.current_folder.clone(),
                app.selected,
                app.grid_scroll.offset(),
                app.bookmark_view_state.clone(),
                app.folder_nav_history_snapshot(),
                format!("{:?}", app.top_level_grid_view.surface()),
                app.pending_return_to_parent.is_pending(),
                app.bookmark_browser_pending.is_some(),
                app.items_are_bookmark_view,
            )
        };
        let main_before = capture_main(&app);
        let target = app.active_viewer_context_id().unwrap();
        let window = app.viewer_context_window(target).unwrap();
        let cancel = app
            .with_viewer_context(target, |owner| {
                assert!(owner.fullscreen_idx.is_none());
                assert_eq!(owner.sidecar_restore_deferred_media_target(&media), Some(0));
                let state = owner.sidecar_restore.as_mut().unwrap();
                let cancel = Arc::clone(state.common.continuation.cancel());
                let (tx, rx) = mpsc::channel();
                drop(tx);
                state.phase = Phase::PreparingPageIndex(PreparingPageIndex {
                    rx,
                    next: PageIndexContinuation::ResumeDisplay,
                });
                cancel
            })
            .unwrap();
        assert!(
            app.active_detached_session
                .is_some_and(|session| session.window_id == window
                    && session.content_phase == crate::app::DetachedSessionContentPhase::Preparing)
        );
        app.poll_sidecar_restore(&ctx);
        assert!(!app.sidecar_restore_active());
        assert!(cancel.load(Ordering::Relaxed));
        assert_eq!(
            app.detached_window_state(window),
            Some(crate::app::DetachedWindowState::Closing)
        );
        app.with_viewer_context(target, |owner| {
            owner.poll_sidecar_restore(&ctx);
            assert!(
                owner.fullscreen_idx.is_none(),
                "a late worker cannot reopen the failed target"
            );
        })
        .unwrap();
        assert_eq!(app.items, main_rows);
        assert_eq!(app.items_generation, main_generation);
        assert!(Arc::ptr_eq(&app.cancel_token, &main_cancel));
        assert!(!main_cancel.load(Ordering::Relaxed));
        assert!(Arc::ptr_eq(&app.page_identity_index, &main_index));
        assert!(app.bookmark_view_state.is_none());
        assert_eq!(capture_main(&app), main_before);
        app.with_viewer_context(sibling, |owner| {
            assert_eq!(owner.items, sibling_before.0);
            assert_eq!(owner.items_generation, sibling_before.1);
            assert!(Arc::ptr_eq(&owner.cancel_token, &sibling_before.2));
            assert!(!owner.cancel_token.load(Ordering::Relaxed));
            assert!(Arc::ptr_eq(&owner.page_identity_index, &sibling_before.3));
            assert_eq!(owner.selected, Some(0));
            assert_eq!(owner.grid_scroll.offset(), 77.0);
        })
        .unwrap();
        app.retire_context(target, "failed_bookmark_fixture", |_| ())
            .unwrap();
        assert!(app.viewer_context_window(target).is_none());
        assert_eq!(capture_main(&app), main_before);
    }

    #[test]
    #[cfg(windows)]
    fn visibility_detached_folder_auto_first_display_completes_or_terminates_its_owner() {
        for outcome in ["success", "main-facet-excludes-page", "resume-refused"] {
            let mut app = crate::app::setup_app_for_test();
            app.settings.sidecar_backup_enabled = false;
            app.settings.tag_sidecar_backup_enabled = false;
            app.settings.auto_fullscreen_image_folders = true;
            app.settings.detached_viewer_open_images_in_window = true;
            let main = app.tmp.path().join("main");
            let folder = app.tmp.path().join("book");
            std::fs::create_dir_all(&main).unwrap();
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(main.join("main.jpg"), b"fixture").unwrap();
            std::fs::write(folder.join("page.jpg"), b"fixture").unwrap();
            app.load_folder_and_finish_for_test(main);
            app.finish_page_identity_preparation_for_test();
            let main_rows = app.items.clone();
            let main_generation = app.items_generation;
            let main_index = Arc::clone(&app.page_identity_index);
            if outcome == "main-facet-excludes-page" {
                app.settings.facet_filter.exts.insert("png".into());
            } else if outcome == "resume-refused" {
                app.settings
                    .file_type_visibility
                    .excluded_extensions
                    .insert("png".into());
                app.settings.book_open_resume = crate::settings::ResumeMode::Resume;
                // Fresh Book adoption reads through the writer's captured FIFO fence.
                // Use the production producer rather than bypassing its immutable snapshot.
                assert!(
                    app.book_resume_writer
                        .as_ref()
                        .unwrap()
                        .record(&folder, 0, None)
                );
            }
            let ctx = egui::Context::default();
            assert!(app.start_active_detached_book_context(
                crate::app::ViewerContextDescriptor::BookFolder {
                    path: folder.clone()
                },
                &ctx,
                None,
                None,
            ));
            let window = app.active_detached_window_id().unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                let result = app
                    .with_active_viewer_context(|owner| {
                        owner.poll_detached_physical_folder_open(&ctx)
                    })
                    .unwrap();
                if matches!(result, crate::app::DetachedPhysicalFolderOpenPoll::Applied) {
                    break;
                }
                assert!(matches!(
                    result,
                    crate::app::DetachedPhysicalFolderOpenPoll::Waiting
                ));
                assert!(
                    std::time::Instant::now() < deadline,
                    "accepted scan did not arrive"
                );
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            assert!(
                app.with_active_viewer_context(|owner| {
                    owner.sidecar_restore_detached_auto_fullscreen_wait_active()
                })
                .unwrap()
            );
            app.with_active_viewer_context(|owner| {
                owner.finish_page_identity_preparation_for_test()
            })
            .unwrap();
            // DetachedPhysical ignores main-only facets. Resume refusal also uses
            // the ordinary first-page path, retaining the requesting reader owner.
            assert!(
                app.with_active_viewer_context(|owner| {
                    owner.fullscreen_idx == Some(0)
                        && owner.current_folder.as_ref() == Some(&folder)
                })
                .unwrap()
            );
            assert_ne!(
                app.detached_window_state(window),
                Some(crate::app::DetachedWindowState::Closing),
                "first page remains open: outcome={outcome}"
            );
            if outcome == "resume-refused" {
                assert!(
                    app.with_active_viewer_context(|owner| {
                        owner
                            .fs_feedback_toast
                            .as_ref()
                            .is_some_and(|toast| toast.0.contains("絞り込み中に復元できません"))
                    })
                    .unwrap()
                );
                assert_eq!(app.book_resume_db.as_ref().unwrap().get(&folder), Some(0));
            }
            assert_eq!(app.items, main_rows, "first display cannot alter main rows");
            assert_eq!(app.items_generation, main_generation);
            assert!(Arc::ptr_eq(&app.page_identity_index, &main_index));
        }
    }

    #[test]
    fn active_restore_consumes_invalid_and_sibling_fullscreen_requests() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("book");
        app.sidecar_restore = Some(Box::new(discarded_restore_state(folder.clone())));

        assert!(app.defer_sidecar_restore_fullscreen(
            usize::MAX,
            HistoryTrigger::UserChosen,
            FsOpenMaterialization::Eager,
            FsPageLoadContract::Sequential,
        ));
        assert!(
            app.sidecar_restore
                .as_ref()
                .unwrap()
                .common
                .deferred_fullscreen
                .is_none(),
            "an invalid request is consumed without preserving an intent"
        );

        app.items.push(GridItem::Image(folder.join("page.jpg")));
        assert!(app.defer_sidecar_restore_fullscreen(
            0,
            HistoryTrigger::UserChosen,
            FsOpenMaterialization::DeferredPageTurn,
            FsPageLoadContract::LatestSeek,
        ));
        assert!(
            app.sidecar_restore
                .as_ref()
                .unwrap()
                .common
                .deferred_fullscreen
                .is_none(),
            "a sibling-context request is consumed without mutating fullscreen state"
        );
        assert!(app.fullscreen_idx.is_none());
    }

    #[test]
    fn exit_recovers_dirty_sidecar_owners_from_an_inflight_check() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("book");
        let mut sidecar = crate::sidecar::SidecarFile::new(folder.clone());
        sidecar.set_tags("page.jpg", ["saved-before-restore"]);
        assert!(sidecar.is_dirty());
        app.sidecars.insert(folder.clone(), sidecar);
        let (reservations, _batch) =
            crate::sidecar::prepare_worker_flush_in_place(app.sidecars.values());
        let (tx, rx) = mpsc::channel();
        let worker_completed = Arc::new(AtomicBool::new(false));
        let worker_completed_in_thread = Arc::clone(&worker_completed);
        let (entered_tx, entered_rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            entered_tx.send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
            worker_completed_in_thread.store(true, Ordering::Release);
            drop(tx);
        });
        entered_rx.recv().unwrap();
        let mut state = discarded_restore_state(folder.clone());
        state.phase = Phase::Checking(Checking {
            reservations: Some(reservations),
            rx,
            handle: Some(handle),
            terminal: None,
        });
        app.sidecar_restore = Some(Box::new(state));

        app.resolve_sidecar_restore_for_exit();

        assert!(app.sidecar_restore.is_none());
        assert!(
            worker_completed.load(Ordering::Acquire),
            "the exit owner cannot be resolved before its checking worker is joined"
        );
        assert!(
            app.sidecars
                .get(&folder)
                .is_some_and(|owner| owner.is_dirty()),
            "the established exit flush must regain the exact pre-restore dirty owner"
        );
    }

    #[test]
    fn root_user_close_is_blocked_before_tray_hide_during_restore() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.minimize_to_tray_on_close = true;
        app.window_visible = true;
        let folder = app.tmp.path().join("book");
        app.activate_sidecar_restore_modal_for_test(folder);
        let ctx = egui::Context::default();
        let mut raw = egui::RawInput::default();
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .events
            .push(egui::ViewportEvent::Close);

        let output = crate::test_ui::headless_paint_output(ctx.run_pass(raw, |ctx| {
            let lifecycle = app.accept_root_lifecycle_before_frame(ctx);
            app.consume_input_during_sidecar_restore(ctx);
            assert!(ctx.input(|input| input.viewport().close_requested()));
            app.service_root_lifecycle_tray_checkpoint(ctx, lifecycle);
            app.show_sidecar_restore_dialog(ctx);
        }));
        assert!(app.window_visible);
        assert!(
            output
                .viewport_output
                .get(&egui::ViewportId::ROOT)
                .is_some_and(|viewport| viewport
                    .commands
                    .iter()
                    .any(|command| matches!(command, egui::ViewportCommand::CancelClose))),
            "the root input boundary must reject a semantic user close"
        );
    }

    #[test]
    fn lifecycle_close_is_not_cancelled_by_the_restore_dialog() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("book");
        app.activate_sidecar_restore_modal_for_test(folder);
        app.shutdown_requested.store(true, Ordering::SeqCst);
        let ctx = egui::Context::default();
        let mut raw = egui::RawInput::default();
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .events
            .push(egui::ViewportEvent::Close);

        let output = crate::test_ui::headless_paint_output(ctx.run_pass(raw, |ctx| {
            app.consume_input_during_sidecar_restore(ctx);
            app.show_sidecar_restore_dialog(ctx);
        }));

        assert!(
            output
                .viewport_output
                .get(&egui::ViewportId::ROOT)
                .is_none_or(|viewport| !viewport
                    .commands
                    .iter()
                    .any(|command| matches!(command, egui::ViewportCommand::CancelClose))),
            "the dialog renderer must leave unavoidable process-exit close policy to the root input boundary"
        );
    }

    #[test]
    fn discarded_target_keeps_only_a_current_global_sidecar_snapshot() {
        let current = restore_terminal(RunningWorkerResult::Import(Ok(
            crate::sidecar_import::SidecarImportCompletion::Current {
                sidecar: crate::sidecar::SidecarFile::new(PathBuf::from("C:/book")),
                result: crate::sidecar_import::SidecarImportResult {
                    edits: crate::sidecar_import::ImportFamilyOutcome::NotRequested,
                    tags: crate::sidecar_import::ImportFamilyOutcome::NotRequested,
                    source_validation_error: None,
                    prepare_elapsed: std::time::Duration::ZERO,
                    commit_elapsed: std::time::Duration::ZERO,
                },
            },
        )));
        assert!(current.sidecar.is_some());

        let changed = restore_terminal(RunningWorkerResult::Import(Ok(
            crate::sidecar_import::SidecarImportCompletion::SourceChanged {
                error: "changed".into(),
                result: crate::sidecar_import::SidecarImportResult {
                    edits: crate::sidecar_import::ImportFamilyOutcome::SourceChanged(
                        "changed".into(),
                    ),
                    tags: crate::sidecar_import::ImportFamilyOutcome::NotRequested,
                    source_validation_error: None,
                    prepare_elapsed: std::time::Duration::ZERO,
                    commit_elapsed: std::time::Duration::ZERO,
                },
            },
        )));
        assert!(changed.sidecar.is_none());

        let cancelled = restore_terminal(RunningWorkerResult::Import(Ok(
            crate::sidecar_import::SidecarImportCompletion::Cancelled {
                result: crate::sidecar_import::SidecarImportResult {
                    edits: crate::sidecar_import::ImportFamilyOutcome::Cancelled,
                    tags: crate::sidecar_import::ImportFamilyOutcome::NotRequested,
                    source_validation_error: None,
                    prepare_elapsed: std::time::Duration::ZERO,
                    commit_elapsed: std::time::Duration::ZERO,
                },
            },
        )));
        assert!(cancelled.sidecar.is_none());
    }

    #[test]
    fn discarded_terminal_applies_global_edit_effects_without_hydrating_a_sibling() {
        let mut app = crate::app::setup_app_for_test();
        app.comic_docs.insert("stale-comic".into(), Vec::new());
        app.adjusted_page_keys.insert("stale-adjust".into());
        app.mask_page_keys.insert("stale-mask".into());
        app.tags_cache
            .insert("sibling-item".into(), vec!["keep".into()]);
        app.tag_apply_suggestion_key = Some("stale-key".into());
        app.tag_apply_suggestions
            .push(("stale".into(), "stale".into(), 1, false, 1));
        app.tag_choice_catalog_cache = Some(vec![("stale".into(), "stale".into(), 1, false, 1)]);
        app.tag_apply_selection_cache = Some(((vec![0], Some(0), None), Vec::new(), Vec::new()));
        app.facet_tag_suggestion_cache = Some(("stale".into(), Vec::new()));
        app.facet_tag_counts_cache = Some((std::collections::BTreeMap::new(), 1));
        #[cfg(windows)]
        {
            let stale = crate::video::native_presenter::NativeOverlayTagDef {
                name: "stale".into(),
                tag_key: "stale".into(),
                count: 1,
                pinned: false,
                last_applied_at: 1,
            };
            app.native_overlay_tag_choices_cache = Some(Arc::from([stale.clone()]));
            app.native_overlay_shortcut_tags_cache = Some(Arc::from([stale]));
        }
        let existing_due = std::time::Instant::now() + std::time::Duration::from_secs(10);
        app.smart_folder_metadata_refresh_due = Some(existing_due);
        let mut snapshot = empty_edit_rollup();
        snapshot.adjusted.insert("fresh-adjust".into());
        snapshot.masked.insert("fresh-mask".into());

        app.apply_sidecar_restore_global_effects(RestoreEffects {
            edits_changed: true,
            tags_changed: true,
            comic_changed: true,
            edit_rollup: Some(snapshot),
            tag_cache: Some(std::collections::HashMap::from([(
                "target-item".into(),
                vec!["new".into()],
            )])),
            ..RestoreEffects::default()
        });

        assert!(app.comic_docs.is_empty());
        assert_eq!(
            app.adjusted_page_keys,
            std::collections::BTreeSet::from(["fresh-adjust".to_string()])
        );
        assert_eq!(
            app.mask_page_keys,
            std::collections::BTreeSet::from(["fresh-mask".to_string()])
        );
        assert_eq!(
            app.tags_cache.get("sibling-item"),
            Some(&vec!["keep".to_string()]),
            "discarded target must not hydrate or clear the mounted sibling tag cache"
        );
        assert_eq!(
            app.smart_folder_metadata_refresh_due,
            Some(existing_due),
            "discarded target must not schedule its smart-folder tail on a sibling"
        );
        assert!(app.tag_apply_suggestion_key.is_none());
        assert!(app.tag_apply_suggestions.is_empty());
        assert!(app.tag_choice_catalog_cache.is_none());
        assert!(app.tag_apply_selection_cache.is_none());
        assert!(app.facet_tag_suggestion_cache.is_none());
        assert!(app.facet_tag_counts_cache.is_none());
        #[cfg(windows)]
        {
            assert!(app.native_overlay_tag_choices_cache.is_none());
            assert!(app.native_overlay_shortcut_tags_cache.is_none());
        }
    }

    #[test]
    fn committed_deltas_preserve_existing_indexes_and_rebuild_the_live_facet() {
        use crate::grid_item::ThumbnailState;
        use crate::settings::FacetEditFlag;

        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("book");
        let image = folder.join("page.jpg");
        let page_key = crate::adjustment_db::normalize_path(&image);
        let tag_key = crate::tags_db::item_key_for_path(&image);
        app.current_folder = Some(folder);
        app.items = vec![GridItem::Image(image)];
        app.image_metas = vec![None];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.selected = Some(0);
        app.adjusted_page_keys.insert("keep-existing".into());
        app.tags_cache
            .insert("sibling-item".into(), vec!["#keep".into()]);
        app.settings
            .facet_filter
            .edits
            .insert(FacetEditFlag::Adjustment);
        app.rebuild_visible_indices_preserving_facet_scope();
        assert!(app.visible_indices.is_empty());
        app.tag_apply_suggestion_key = Some("stale".into());

        assert!(
            app.install_sidecar_restore_result(
                None,
                RestoreEffects {
                    edits_changed: true,
                    tags_changed: true,
                    edit_delta: crate::sidecar_import::EditImportDelta {
                        adjusted: vec![page_key.clone()],
                        ..Default::default()
                    },
                    tag_delta: vec![(tag_key.clone(), vec!["#imported".into()])],
                    ..RestoreEffects::default()
                },
            )
            .is_none()
        );

        assert!(app.adjusted_page_keys.contains("keep-existing"));
        assert!(app.adjusted_page_keys.contains(&page_key));
        assert_eq!(
            app.tags_cache.get("sibling-item"),
            Some(&vec!["#keep".to_string()])
        );
        assert_eq!(
            app.tags_cache.get(&tag_key),
            Some(&vec!["#imported".to_string()])
        );
        assert_eq!(app.visible_indices, vec![0]);
        assert_eq!(app.selected, Some(0));
        assert!(app.tag_apply_suggestion_key.is_none());
    }

    #[test]
    fn thumbnail_requests_do_not_enter_the_cancelled_queue_during_restore() {
        use crate::grid_item::ThumbnailState;

        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("book");
        app.current_folder = Some(folder.clone());
        app.items = vec![GridItem::Image(folder.join("page.jpg"))];
        app.image_metas = vec![Some((1, 2))];
        app.thumbnails = vec![ThumbnailState::Pending];
        let queue: Arc<NotifyQueue> = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
        app.reload_queue = Some(Arc::clone(&queue));
        app.sidecar_restore = Some(Box::new(discarded_restore_state(folder)));

        app.enqueue_priority_thumbnail(0);

        assert!(app.requested.is_empty());
        assert!(queue.0.lock().unwrap().is_empty());
        app.sidecar_restore = None;
        app.enqueue_priority_thumbnail(0);
        assert_eq!(app.requested.len(), 1);
        assert_eq!(queue.0.lock().unwrap().len(), 1);
    }

    #[test]
    fn stale_preview_result_releases_only_its_exact_request_owner() {
        use crate::grid_item::ThumbnailState;

        let mut requested = ThumbnailRequests::default();
        let mut thumbnails = vec![ThumbnailState::Pending];
        requested.insert_with_edit_preview_epoch(0, false, Some(4));
        requested.mark_finalized_for_test(0);

        cleanup_stale_edit_preview_request(&mut requested, &mut thumbnails, 0, 4);

        assert!(requested.is_empty());
        assert!(!requested.any_finalized_image_wait());
        assert!(matches!(thumbnails[0], ThumbnailState::Evicted));

        requested.insert_with_edit_preview_epoch(0, false, Some(5));
        requested.mark_finalized_for_test(0);
        thumbnails[0] = ThumbnailState::Pending;

        cleanup_stale_edit_preview_request(&mut requested, &mut thumbnails, 0, 4);

        assert_eq!(requested.get(&0), Some(&false));
        assert!(requested.owner_matches_edit_preview_epoch(0, 5));
        assert!(requested.finalized_image_wait(0));
        assert!(matches!(thumbnails[0], ThumbnailState::Pending));
    }

    #[test]
    fn ordinary_flush_producers_leave_the_dirty_owner_for_the_restore_worker() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("book");
        let mut sidecar = crate::sidecar::SidecarFile::new(folder.clone());
        sidecar.set_tags("page.jpg", ["pending"]);
        sidecar.set_dirty_since_for_test(
            std::time::Instant::now() - crate::sidecar::PERIODIC_FLUSH_INTERVAL,
        );
        app.sidecars.insert(folder.clone(), sidecar);
        app.page_edit_tool_had_canvas = true;
        app.sidecar_restore = Some(Box::new(discarded_restore_state(folder.clone())));

        app.flush_periodic_sidecars();
        app.flush_sidecars_when_page_edit_ends();

        assert!(app.sidecars.get(&folder).unwrap().is_dirty());
        assert!(!app.page_edit_tool_had_canvas);
    }

    #[test]
    fn refreshed_cache_never_replaces_an_existing_dirty_owner() {
        fn assert_unsaved_owner_is_retained(app: &App, folder: &Path) {
            let retained = app.sidecars.get(folder).expect("dirty owner retained");
            assert!(retained.is_dirty());
            assert_eq!(
                retained
                    .items()
                    .get("page.jpg")
                    .and_then(|entry| entry.tags.as_ref()),
                Some(&vec!["#unsaved".to_string()])
            );
        }

        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("invalid");
        let mut dirty = crate::sidecar::SidecarFile::disabled_placeholder(folder.clone());
        dirty.set_tags("page.jpg", ["unsaved"]);
        app.sidecars.insert(folder.clone(), dirty);

        let warning = app
            .install_sidecar_restore_cache_owner(crate::sidecar::SidecarFile::new(folder.clone()));
        assert!(
            warning.is_some(),
            "probe Current must report the retained owner"
        );
        assert_unsaved_owner_is_retained(&app, &folder);

        let warning = app.disable_sidecar_restore_cache_owner(&folder);
        assert!(
            warning.is_some(),
            "a placeholder must not replace dirty state"
        );
        assert_unsaved_owner_is_retained(&app, &folder);

        let mut state = discarded_restore_state(folder.clone());
        app.apply_sidecar_cache_refresh(
            &mut state.common,
            CacheRefreshCompletion {
                sidecar: CacheRefreshResult::Disabled {
                    sidecar: crate::sidecar::SidecarFile::disabled_placeholder(folder.clone()),
                    error: "invalid source".into(),
                },
                recovered_db_state: None,
                warning: None,
            },
        );
        assert!(state.common.warning.as_deref().is_some_and(|warning| {
            warning.contains("未保存変更を保持") && warning.contains("invalid source")
        }));
        assert_unsaved_owner_is_retained(&app, &folder);
    }

    #[test]
    fn dirty_write_disabled_owner_rejects_and_evicts_a_reuse_proof() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("proof-conflict");
        let data = app.tmp.path().join("proof-conflict-data");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        drop(crate::adjustment_db::AdjustmentDb::open_at(&data.join("adjustment.db")).unwrap());
        drop(crate::tags_db::TagsDb::open_at(&data.join("tags.db")).unwrap());
        let mut disk = crate::sidecar::SidecarFile::new(folder.clone());
        disk.set_tags("page.jpg", ["#disk"]);
        assert!(disk.flush_blocking());
        let crate::sidecar::SidecarImportLoad::Loaded(loaded) =
            crate::sidecar::SidecarFile::load_for_import(&folder)
        else {
            panic!("fixture sidecar must load");
        };
        let (_, crate::sidecar::SidecarImportSource::Disk(token)) = loaded.into_parts() else {
            panic!("fixture must have a disk token");
        };
        let folder_key = crate::adjustment_db::normalize_path(&folder);
        crate::adjustment_db::AdjustmentDb::open_at(&data.join("adjustment.db"))
            .unwrap()
            .sidecar_sync_upsert(&folder_key, token.sync_marker())
            .unwrap();
        crate::tags_db::TagsDb::open_at(&data.join("tags.db"))
            .unwrap()
            .sidecar_sync_upsert(&folder_key, token.sync_marker())
            .unwrap();
        let checked = crate::sidecar_import::probe_for_restore(
            &folder,
            &data,
            crate::sidecar_import::ImportFamilies::ALL,
            &AtomicBool::new(false),
            None,
            true,
        );
        let proof = checked.proof_candidate.expect("synchronized proof");
        assert!(app.sidecar_probe_reuse.publish(proof).is_empty());

        let mut dirty = crate::sidecar::SidecarFile::disabled_placeholder(folder.clone());
        dirty.set_tags("page.jpg", ["#unsaved"]);
        app.sidecars.insert(folder.clone(), dirty);
        let warning = app
            .install_sidecar_restore_cache_owner(crate::sidecar::SidecarFile::new(folder.clone()));
        assert!(warning.is_some());
        app.clear_sidecar_probe_reuse(&folder);

        assert!(app.sidecar_probe_reuse.candidate(&folder).is_none());
        let retained = app.sidecars.get(&folder).expect("dirty owner retained");
        assert!(retained.is_dirty());
        assert_eq!(
            retained
                .items()
                .get("page.jpg")
                .and_then(|entry| entry.tags.as_ref()),
            Some(&vec!["#unsaved".to_string()])
        );
    }

    fn create_recovery_edit_stores(data_dir: &Path) {
        drop(crate::adjustment_db::AdjustmentDb::open_at(&data_dir.join("adjustment.db")).unwrap());
        drop(
            crate::local_adjust_db::LocalAdjustDb::open_at(&data_dir.join("local_adjust.db"))
                .unwrap(),
        );
        drop(crate::mask_db::MaskDb::open_at(&data_dir.join("mask.db")).unwrap());
        drop(crate::conceal_db::ConcealDb::open_at(&data_dir.join("conceal.db")).unwrap());
        drop(crate::comic_db::ComicDb::open_at(&data_dir.join("comic.db")).unwrap());
        drop(crate::rotation_db::RotationDb::open_at(&data_dir.join("rotation.db")).unwrap());
        drop(crate::export_crop::CropDb::open_at(&data_dir.join("export_crop.db")).unwrap());
    }

    #[test]
    fn unknown_commit_recovery_reads_authoritative_edit_and_tag_state() {
        let temp = tempfile::TempDir::new().unwrap();
        create_recovery_edit_stores(temp.path());
        let page_key = "c:/book/page.jpg";
        let adjustment =
            crate::adjustment_db::AdjustmentDb::open_at(&temp.path().join("adjustment.db"))
                .unwrap();
        adjustment
            .set_page_params(page_key, &crate::adjustment::AdjustParams::default())
            .unwrap();
        let mut tags = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();
        tags.set_item_tags(page_key, ["recovered"], crate::tags_db::source::EDIT)
            .unwrap();
        drop(tags);

        let recovered = load_recovered_db_state(
            temp.path(),
            crate::sidecar_import::ImportFamilies {
                edits: true,
                tags: true,
            },
            &[page_key.to_string()],
        )
        .unwrap();

        assert!(recovered.edit_rollup.unwrap().adjusted.contains(page_key));
        assert_eq!(
            recovered.tag_cache.unwrap().get(page_key),
            Some(&vec!["#recovered".to_string()])
        );
    }

    #[test]
    fn unknown_commit_recovery_strict_tag_failure_is_finite_and_not_empty_success() {
        let temp = tempfile::TempDir::new().unwrap();
        drop(rusqlite::Connection::open(temp.path().join("tags.db")).unwrap());
        let started = std::time::Instant::now();

        let error = match load_recovered_db_state(
            temp.path(),
            crate::sidecar_import::ImportFamilies {
                edits: false,
                tags: true,
            },
            &["c:/book/page.jpg".to_string()],
        ) {
            Ok(_) => panic!("missing item_tags must not become an authoritative empty cache"),
            Err(error) => error,
        };

        assert!(error.contains("3回"), "{error}");
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn cache_refresh_recovers_a_stable_missing_owner_after_target_cancellation() {
        let temp = tempfile::TempDir::new().unwrap();
        let folder = temp.path().join("book");
        std::fs::create_dir_all(&folder).unwrap();
        let state = discarded_restore_state(folder.clone());
        state
            .common
            .continuation
            .cancel()
            .store(true, Ordering::Relaxed);
        assert!(state.common.continuation.cancel().load(Ordering::Relaxed));
        match load_current_sidecar_cache(&folder, crate::sidecar_import::ImportFamilies::ALL) {
            CacheRefreshResult::Current(sidecar) => assert_eq!(sidecar.folder(), folder),
            CacheRefreshResult::Disabled { error, .. } => {
                panic!("stable Missing source must remain usable: {error}")
            }
        }
    }

    #[test]
    fn cache_refresh_disables_a_corrupt_source_instead_of_returning_a_stale_owner() {
        let temp = tempfile::TempDir::new().unwrap();
        let folder = temp.path().join("book");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(crate::sidecar::SIDECAR_FILENAME), b"not-json").unwrap();
        match load_current_sidecar_cache(&folder, crate::sidecar_import::ImportFamilies::ALL) {
            CacheRefreshResult::Current(_) => panic!("corrupt source must not be installable"),
            CacheRefreshResult::Disabled { sidecar, error } => {
                assert_eq!(sidecar.folder(), folder);
                assert!(error.contains("読み直せません"), "{error}");
            }
        }
    }

    #[test]
    fn cache_refresh_keeps_a_stable_semantically_invalid_source_write_disabled() {
        let temp = tempfile::TempDir::new().unwrap();
        let folder = temp.path().join("book");
        std::fs::create_dir_all(&folder).unwrap();
        let mut source = crate::sidecar::SidecarFile::new(folder.clone());
        source.set_adjust("../escape.jpg", crate::adjustment::AdjustParams::default());
        source.set_tags("page.jpg", ["#valid"]);
        assert!(source.flush_blocking());
        let source_path = folder.join(crate::sidecar::SIDECAR_FILENAME);
        let original = std::fs::read(&source_path).unwrap();
        let CacheRefreshResult::Disabled { mut sidecar, error } = load_current_sidecar_cache(
            &folder,
            crate::sidecar_import::ImportFamilies {
                edits: false,
                tags: true,
            },
        ) else {
            panic!("an invalid unrequested edit must still disable whole-file writes");
        };
        assert!(error.contains("writes are disabled"), "{error}");
        sidecar.set_tags("page.jpg", ["#changed"]);
        assert!(!sidecar.flush_blocking());
        assert_eq!(std::fs::read(source_path).unwrap(), original);
    }
}
