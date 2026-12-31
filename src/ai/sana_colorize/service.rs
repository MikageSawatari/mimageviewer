//! One worker owns all five Sana sessions. No inference or I/O holds queue locks.
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use crate::previous_run_diagnostics::checkpoint::{
    CheckpointPublisher, DiagnosticBackend, JobStage, JobUpdate,
};
use eframe::egui;

use super::AiColorizeResult;
use super::disk::AiColorizeDiskCache;
use super::input::{AiColorizeInputKind, SanaInput};
use super::key::AiColorizeKey;
use super::session::{SanaSessions, SessionLoadError};
use super::tags::AiColorizeTags;

const MEMORY_CAPACITY: usize = 64;
const SANA_SESSION_IDLE_RELEASE: Duration = Duration::from_secs(60);
static NEXT_DISPLAY_GENERATION: AtomicU64 = AtomicU64::new(1);

/// One display unit shares a generation; its reading order breaks ties.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DisplayPriority {
    pub generation: u64,
    pub rank: usize,
}

impl Ord for DisplayPriority {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.generation
            .cmp(&other.generation)
            .then_with(|| other.rank.cmp(&self.rank))
    }
}

impl PartialOrd for DisplayPriority {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

pub(crate) fn next_display_generation() -> u64 {
    NEXT_DISPLAY_GENERATION.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ClosedReason {
    Checking,
    NotInstalled,
    RemovalPending,
    ModeRestricted,
    DirectMlUnavailable(String),
    WorkerStopped,
    Shutdown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SuspensionReason {
    Remote,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Admission {
    // The verified pack root is part of admission, so installation changes and
    // acceptance become visible at the same queue-lock boundary.
    Accepting(PathBuf),
    Suspended(SuspensionReason),
    Closed(ClosedReason),
}
impl Admission {
    fn log_reason(&self) -> &'static str {
        match self {
            Self::Accepting(_) => "accepting",
            Self::Suspended(SuspensionReason::Remote) => "remote",
            Self::Closed(reason) => match reason {
                ClosedReason::Checking => "checking",
                ClosedReason::NotInstalled => "not_installed",
                ClosedReason::RemovalPending => "removal_pending",
                ClosedReason::ModeRestricted => "mode_restricted",
                ClosedReason::DirectMlUnavailable(_) => "directml_unavailable",
                ClosedReason::WorkerStopped => "worker_stopped",
                ClosedReason::Shutdown => "shutdown",
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Priority {
    Display,
    Background,
}

impl Priority {
    fn label(self) -> &'static str {
        match self {
            Self::Display => "display",
            Self::Background => "background",
        }
    }
}

/// One subscriber's priority, shared from job creation through its final entry.
/// Keeping this owner alone never keeps a service subscription alive.
#[derive(Clone)]
pub(crate) struct SubscriptionPriority(Arc<SubscriptionPriorityInner>);

struct SubscriptionPriorityInner {
    // Scheduling publishes generation and rank together; diagnostics owns no order.
    priority: PriorityOwner,
    service: OnceLock<Weak<Shared>>,
    trace: OnceLock<Arc<super::telemetry::PageTrace>>,
}

enum PriorityOwner {
    Scheduling(Mutex<Option<DisplayPriority>>),
    Diagnostic,
}

impl From<Priority> for SubscriptionPriority {
    fn from(priority: Priority) -> Self {
        Self(Arc::new(SubscriptionPriorityInner {
            priority: PriorityOwner::Scheduling(Mutex::new(match priority {
                Priority::Display => Some(DisplayPriority {
                    generation: next_display_generation(),
                    rank: 0,
                }),
                Priority::Background => None,
            })),
            service: OnceLock::new(),
            trace: OnceLock::new(),
        }))
    }
}

impl SubscriptionPriority {
    pub(crate) fn diagnostic_owner() -> Self {
        Self(Arc::new(SubscriptionPriorityInner {
            priority: PriorityOwner::Diagnostic,
            service: OnceLock::new(),
            trace: OnceLock::new(),
        }))
    }

    #[cfg(test)]
    pub(crate) fn is_scheduling(&self) -> bool {
        matches!(&self.0.priority, PriorityOwner::Scheduling(_))
    }

    pub(crate) fn get(&self) -> Priority {
        if self.display_priority().is_some() {
            Priority::Display
        } else {
            Priority::Background
        }
    }

    pub(crate) fn display_priority(&self) -> Option<DisplayPriority> {
        match &self.0.priority {
            PriorityOwner::Scheduling(order) => *order.lock().unwrap_or_else(|e| e.into_inner()),
            PriorityOwner::Diagnostic => None,
        }
    }

    #[cfg(test)]
    fn display_order(&self) -> u64 {
        self.display_priority().map_or(0, |value| value.generation)
    }

    pub(crate) fn set(&self, priority: Priority) -> bool {
        self.set_priority(priority, None)
    }

    /// A new unit replaces both values; repeated publication of that unit is stable.
    pub(crate) fn set_display(&self, display: DisplayPriority) -> bool {
        self.set_priority(Priority::Display, Some(display))
    }

    fn set_priority(&self, priority: Priority, display: Option<DisplayPriority>) -> bool {
        let order = match &self.0.priority {
            PriorityOwner::Scheduling(order) => order,
            PriorityOwner::Diagnostic => {
                if crate::perf::is_enabled()
                    && let Some(trace) = self.0.trace.get()
                {
                    trace.display(priority == Priority::Display, Instant::now());
                }
                return false;
            }
        };
        if !Self::would_update(order, priority, display) {
            return false;
        }
        let changed = if let Some(shared) = self.0.service.get().and_then(Weak::upgrade) {
            // Queue then owner is the same lock order as selection. Serialize
            // the change with Condvar::wait so notification cannot be lost.
            let state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            let changed = Self::update(order, priority, display);
            drop(state);
            if changed {
                #[cfg(test)]
                shared
                    .priority_notifications
                    .fetch_add(1, Ordering::Relaxed);
                shared.changed.notify_one();
            }
            changed
        } else {
            Self::update(order, priority, display)
        };
        if changed && crate::perf::is_enabled() {
            if let Some(trace) = self.0.trace.get() {
                trace.display(priority == Priority::Display, Instant::now());
            }
        }
        changed
    }

    pub(crate) fn attach_page_trace(
        &self,
        idx: usize,
        context: String,
        composite_key: String,
        items_generation: u64,
        display: bool,
    ) {
        if crate::perf::is_enabled() {
            self.0.trace.get_or_init(|| {
                let trace = Arc::new(super::telemetry::PageTrace::new(
                    idx,
                    context,
                    composite_key,
                    items_generation,
                    display,
                    Instant::now(),
                ));
                trace.request();
                trace
            });
        }
    }

    pub(crate) fn perf_fields(&self) -> Vec<(&'static str, mimageviewer_safe_log::SafeValue)> {
        if crate::perf::is_enabled() {
            if let Some(trace) = self.0.trace.get() {
                let mut fields = trace.perf_fields();
                fields.push(("priority", crate::perf_value!(self.get().label())));
                return fields;
            }
        }
        Vec::new()
    }

    pub(crate) fn record_page_complete(&self, outcome: &'static str, reason: Option<&str>) {
        if matches!(&self.0.priority, PriorityOwner::Diagnostic) {
            if crate::perf::is_enabled()
                && let Some(trace) = self.0.trace.get()
            {
                trace.complete(outcome, reason);
            }
        } else {
            self.record_page_complete_for_display(outcome, reason, self.get() == Priority::Display);
        }
    }

    pub(crate) fn record_page_complete_for_display(
        &self,
        outcome: &'static str,
        reason: Option<&str>,
        display: bool,
    ) {
        if crate::perf::is_enabled() {
            if let Some(trace) = self.0.trace.get() {
                trace.display(display, Instant::now());
                trace.complete(outcome, reason);
            }
        }
    }

    pub(crate) fn record_adopted_texture(&self, texture: egui::TextureId) {
        if crate::perf::is_enabled() {
            if let Some(trace) = self.0.trace.get() {
                trace.adopted_texture(format!("{texture:?}"));
            }
        }
    }

    fn record_source(&self, key: AiColorizeKey, source: &'static str, request_id: u64) {
        if crate::perf::is_enabled() {
            if let Some(trace) = self.0.trace.get() {
                trace.source(key.hex(), source, request_id);
            }
        }
    }

    fn record_submit(&self, model: &str, key: AiColorizeKey, request_id: u64, coalesced: bool) {
        if crate::perf::is_enabled() {
            if let Some(trace) = self.0.trace.get() {
                trace.submitted(key.hex(), request_id, coalesced, self.get().label());
            } else {
                crate::perf_event!(
                    "ai_colorize",
                    "submit",
                    optional_key = Some(&key.hex()),
                    seq = 0,
                    {
                        "request_id": request_id,
                        "coalesced": coalesced,
                        "model": model,
                        "priority": self.get().label(),
                        "display": (self.get() == Priority::Display),
                    },
                );
            }
        }
    }

    fn would_update(
        order: &Mutex<Option<DisplayPriority>>,
        priority: Priority,
        display: Option<DisplayPriority>,
    ) -> bool {
        let order = order.lock().unwrap_or_else(|e| e.into_inner());
        match (priority, *order, display) {
            (Priority::Background, current, _) => current.is_some(),
            (Priority::Display, None, _) => true,
            (Priority::Display, Some(current), Some(next)) => next.generation > current.generation,
            (Priority::Display, Some(_), None) => false,
        }
    }

    fn update(
        order: &Mutex<Option<DisplayPriority>>,
        priority: Priority,
        display: Option<DisplayPriority>,
    ) -> bool {
        let mut order = order.lock().unwrap_or_else(|e| e.into_inner());
        match (priority, *order, display) {
            (Priority::Background, None, _) | (Priority::Display, Some(_), None) => return false,
            (Priority::Display, Some(current), Some(next))
                if next.generation <= current.generation =>
            {
                return false;
            }
            _ => {}
        }
        *order = match priority {
            Priority::Background => None,
            Priority::Display => Some(display.unwrap_or_else(|| DisplayPriority {
                generation: next_display_generation(),
                rank: 0,
            })),
        };
        true
    }

    pub(crate) fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    fn bind(&self, shared: &Arc<Shared>) {
        let bound = self.0.service.get_or_init(|| Arc::downgrade(shared));
        assert!(
            bound.ptr_eq(&Arc::downgrade(shared)),
            "a Sana subscription priority belongs to one service"
        );
    }
}

/// The viewport belongs to the subscriber captured at submission, never to the
/// worker's current UI context. Every coalesced subscriber retains its own wake.
#[derive(Clone)]
pub(crate) struct Waker {
    pub context: egui::Context,
    pub viewport: egui::ViewportId,
}

#[derive(Clone, Debug)]
pub(crate) enum TicketState {
    Waiting,
    Ready(Arc<AiColorizeResult>),
    Failed(String),
    Cancelled(Admission),
    Rejected(Admission),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WaitCancelled;

struct TicketSlot {
    // OnceLock makes UI observation lock-free and preserves Ready past LRU eviction.
    terminal: OnceLock<TerminalPublication>,
    wait_gate: Mutex<()>,
    changed: Condvar,
    waker: Option<Waker>,
    priority: SubscriptionPriority,
}

/// State and publication time become observable through one atomic publication.
struct TerminalPublication {
    state: TicketState,
    published_at: Instant,
}

impl TicketSlot {
    fn new(waker: Option<Waker>, priority: SubscriptionPriority) -> Arc<Self> {
        Arc::new(Self {
            terminal: OnceLock::new(),
            wait_gate: Mutex::new(()),
            changed: Condvar::new(),
            waker,
            priority,
        })
    }

    /// Publish without invoking an egui callback. Queue transitions use this
    /// while holding their lock so unwinding cannot strand a removed slot.
    fn publish_terminal(&self, terminal: TicketState) -> bool {
        let gate = self.wait_gate.lock().unwrap_or_else(|e| e.into_inner());
        let published = self
            .terminal
            .set(TerminalPublication {
                state: terminal,
                published_at: Instant::now(),
            })
            .is_ok();
        drop(gate);
        if published {
            self.changed.notify_all();
            if crate::perf::is_enabled() {
                match &self.terminal.get().unwrap().state {
                    TicketState::Failed(reason) => {
                        self.priority.record_page_complete("failed", Some(reason))
                    }
                    TicketState::Cancelled(reason) => self
                        .priority
                        .record_page_complete("cancelled", Some(reason.log_reason())),
                    TicketState::Rejected(reason) => self
                        .priority
                        .record_page_complete("unavailable", Some(reason.log_reason())),
                    _ => {}
                }
            }
        }
        published
    }

    fn wake(&self) {
        if let Some(waker) = &self.waker {
            waker.context.request_repaint_of(waker.viewport);
        }
    }

    fn complete(&self, terminal: TicketState) {
        if self.publish_terminal(terminal) {
            self.wake();
        }
    }
}

impl Drop for TicketSlot {
    fn drop(&mut self) {
        if crate::perf::is_enabled() && self.terminal.get().is_none() {
            self.priority
                .record_page_complete("cancelled", Some("subscription_dropped"));
        }
    }
}

#[derive(Clone)]
pub(crate) struct AiColorizeTicket {
    slot: Arc<TicketSlot>,
    request_id: u64,
}

impl AiColorizeTicket {
    /// Nonblocking, including while the worker is loading or publishing a result.
    pub(crate) fn state(&self) -> TicketState {
        self.slot
            .terminal
            .get()
            .map(|terminal| terminal.state.clone())
            .unwrap_or(TicketState::Waiting)
    }

    /// Publication on the service worker, including immediate terminal submits;
    /// this is independent of when a UI first polls Ready.
    pub(crate) fn terminal_published_at(&self) -> Option<Instant> {
        self.slot
            .terminal
            .get()
            .map(|terminal| terminal.published_at)
    }

    #[cfg(test)]
    pub(crate) fn complete_for_test(&self, state: TicketState) {
        self.slot.complete(state);
    }

    /// Worker-only wait. A raw AtomicBool cannot notify a Condvar, so a bounded
    /// Condvar timeout observes caller cancellation even if inference is stalled.
    /// Caller cancellation is local to this wait; it never publishes Cancelled
    /// to sibling tickets (only admission transitions do that).
    pub(crate) fn wait_blocking(&self, cancel: &AtomicBool) -> Result<TicketState, WaitCancelled> {
        self.wait_with(cancel, || {})
    }

    fn wait_with(
        &self,
        cancel: &AtomicBool,
        mut before_wait: impl FnMut(),
    ) -> Result<TicketState, WaitCancelled> {
        let mut gate = self
            .slot
            .wait_gate
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err(WaitCancelled);
            }
            if let Some(terminal) = self.slot.terminal.get() {
                return Ok(terminal.state.clone());
            }
            before_wait();
            gate = self
                .slot
                .changed
                .wait_timeout(gate, Duration::from_millis(25))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    pub(crate) fn priority(&self) -> &SubscriptionPriority {
        &self.slot.priority
    }
}

struct Request {
    id: u64,
    key: AiColorizeKey,
    input: Arc<SanaInput>,
    tags: AiColorizeTags,
    subscribers: Vec<Weak<TicketSlot>>,
}

#[derive(Clone)]
enum RunStop {
    Live,
    NoSubscribers,
    Admission(Admission),
    Publishing,
}

struct Active {
    id: u64,
    key: AiColorizeKey,
    subscribers: Vec<Weak<TicketSlot>>,
    stop: RunStop,
}

struct State {
    admission: Admission,
    revision: u64,
    next_id: u64,
    queued: VecDeque<Request>,
    active: Option<Active>,
    // MRU is the back. This is reuse storage, not a completion mailbox.
    memory: VecDeque<(AiColorizeKey, Arc<AiColorizeResult>)>,
    failed: HashMap<AiColorizeKey, String>,
    loading_sessions: bool,
    export_leases: usize,
    // Only the worker writes the loaded-session descriptor and its idle clock.
    // Sharing the descriptor under the queue lock lets activity ignore unloaded
    // sessions without waking a worker that has no retention deadline.
    loaded_sessions: Option<LoadedSessions>,
    early_release: bool,
    display_activity_at: Option<Instant>,
    #[cfg(test)]
    display_activity_calls: usize,
    shutdown: bool,
    worker_exited: bool,
    #[cfg(test)]
    wait_observer: Option<std::sync::mpsc::Sender<WorkerWaitObservation>>,
    #[cfg(test)]
    admission_wait_observer: Option<std::sync::mpsc::Sender<()>>,
    #[cfg(test)]
    active_cleared_gate: Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>,
}

#[cfg(test)]
struct WorkerWaitObservation {
    timeout: Option<Duration>,
    idle_since: Option<Instant>,
    revision: u64,
}

struct Shared {
    kind: AiColorizeInputKind,
    state: Mutex<State>,
    changed: Condvar,
    disk: Option<AiColorizeDiskCache>,
    activity: Arc<AtomicUsize>,
    idle_activity: std::sync::OnceLock<crate::idle_prepare::owner::IdleActivitySource>,
    diagnostic_checkpoint: Mutex<Option<CheckpointPublisher>>,
    #[cfg(test)]
    priority_notifications: AtomicUsize,
}

#[derive(Debug)]
pub(super) struct SanaInferError {
    reason: String,
    device_lost: bool,
}

impl From<crate::ai::AiError> for SanaInferError {
    fn from(error: crate::ai::AiError) -> Self {
        Self {
            device_lost: crate::ai::failed_due_to_device_loss(&error),
            reason: error.to_string(),
        }
    }
}

impl Shared {
    fn model_id(&self) -> &'static str {
        match self.kind {
            AiColorizeInputKind::Sana => crate::sana_colorize_addon::MODEL_ID,
            AiColorizeInputKind::LightV6 => crate::light_v6_colorize_addon::MODEL_ID,
        }
    }
}

/// The only injectable boundary. Tests can stop at individual step boundaries
/// without a GPU, ORT initialization, sleeps, or access to the normal profile.
pub(super) trait SanaRunner: Send + 'static {
    fn diagnostic_backend(&self) -> DiagnosticBackend {
        DiagnosticBackend::DirectMl
    }
    fn load_sessions(&mut self, model_dir: &Path) -> Result<(), SessionLoadError>;
    fn release_sessions(&mut self);
    fn infer(
        &mut self,
        input: &SanaInput,
        tags: AiColorizeTags,
        cancelled: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AiColorizeResult>, SanaInferError>;
    fn step_counts(&self) -> (usize, usize) {
        (0, 0)
    }
}

struct DirectMlRunner {
    sessions: Option<SanaSessions>,
}

impl SanaRunner for DirectMlRunner {
    fn load_sessions(&mut self, model_dir: &Path) -> Result<(), SessionLoadError> {
        self.sessions = Some(SanaSessions::load(model_dir)?);
        Ok(())
    }
    fn release_sessions(&mut self) {
        self.sessions = None;
    }
    fn infer(
        &mut self,
        input: &SanaInput,
        tags: AiColorizeTags,
        cancelled: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AiColorizeResult>, SanaInferError> {
        self.sessions
            .as_mut()
            .expect("sessions loaded by worker")
            .infer(input, tags, cancelled)
            .map_err(SanaInferError::from)
    }
    fn step_counts(&self) -> (usize, usize) {
        self.sessions.as_ref().map_or((0, 0), |s| s.last_stats())
    }
}

pub(crate) struct SanaColorizeService {
    shared: Arc<Shared>,
}

/// One export operation keeps sessions across all of its pages. The guard owns
/// shared worker state, not the service owner, so it never postpones shutdown.
#[must_use]
pub(crate) struct ExportLease {
    shared: Arc<Shared>,
}

impl Drop for ExportLease {
    fn drop(&mut self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.export_leases -= 1;
        let last = state.export_leases == 0;
        drop(state);
        if last {
            self.shared.changed.notify_all();
        }
    }
}

impl SanaColorizeService {
    pub(crate) fn input_kind(&self) -> AiColorizeInputKind {
        self.shared.kind
    }

    pub(crate) fn owns_priority(&self, owner: &SubscriptionPriority) -> bool {
        owner
            .0
            .service
            .get()
            .is_some_and(|bound| bound.ptr_eq(&Arc::downgrade(&self.shared)))
    }

    /// Construction only spawns a worker. Runtime initialization, disk access,
    /// and all five session loads happen after its first live request is popped.
    /// `activity` is the App's shared LocalAiActivityLease counter in stage B.
    pub(crate) fn new(data_dir: &Path, activity: Arc<AtomicUsize>) -> std::io::Result<Self> {
        Self::with_runner(
            Box::new(DirectMlRunner { sessions: None }),
            Some(AiColorizeDiskCache::new(data_dir)),
            activity,
            SANA_SESSION_IDLE_RELEASE,
        )
    }

    pub(crate) fn new_light_v6(
        data_dir: &Path,
        activity: Arc<AtomicUsize>,
        target: super::light_v6::LightV6ExecutionTarget,
    ) -> std::io::Result<Self> {
        Self::with_runner_for_kind(
            Box::new(super::light_v6::LightV6Runner::new(target)),
            Some(AiColorizeDiskCache::new(data_dir)),
            activity,
            SANA_SESSION_IDLE_RELEASE,
            AiColorizeInputKind::LightV6,
        )
    }

    pub(crate) fn key_for(&self, input: &SanaInput, tags: AiColorizeTags) -> AiColorizeKey {
        assert_eq!(input.kind, self.shared.kind, "input belongs to this model");
        AiColorizeKey::new(input, tags, self.shared.model_id())
    }

    fn with_runner(
        runner: Box<dyn SanaRunner>,
        disk: Option<AiColorizeDiskCache>,
        activity: Arc<AtomicUsize>,
        idle_release: Duration,
    ) -> std::io::Result<Self> {
        Self::with_runner_for_kind(
            runner,
            disk,
            activity,
            idle_release,
            AiColorizeInputKind::Sana,
        )
    }

    fn with_runner_for_kind(
        runner: Box<dyn SanaRunner>,
        disk: Option<AiColorizeDiskCache>,
        activity: Arc<AtomicUsize>,
        idle_release: Duration,
        kind: AiColorizeInputKind,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            kind,
            state: Mutex::new(State {
                admission: Admission::Closed(ClosedReason::Checking),
                revision: 0,
                next_id: 0,
                queued: VecDeque::new(),
                active: None,
                memory: VecDeque::new(),
                failed: HashMap::new(),
                loading_sessions: false,
                export_leases: 0,
                loaded_sessions: None,
                early_release: false,
                display_activity_at: None,
                #[cfg(test)]
                display_activity_calls: 0,
                shutdown: false,
                worker_exited: false,
                #[cfg(test)]
                wait_observer: None,
                #[cfg(test)]
                admission_wait_observer: None,
                #[cfg(test)]
                active_cleared_gate: None,
            }),
            changed: Condvar::new(),
            disk,
            activity,
            idle_activity: std::sync::OnceLock::new(),
            diagnostic_checkpoint: Mutex::new(None),
            #[cfg(test)]
            priority_notifications: AtomicUsize::new(0),
        });
        let worker = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("ai-colorize-worker".into())
            .spawn(move || {
                // This outer guard outlives run's runner, sessions and activity
                // lease on both normal return and unwind.
                let _exit = WorkerExitGuard(Arc::clone(&worker));
                run(worker, runner, idle_release);
            })?;
        Ok(Self { shared })
    }

    pub(crate) fn set_idle_prepare_source(
        &self,
        source: crate::idle_prepare::owner::IdleActivitySource,
    ) {
        let _ = self.shared.idle_activity.set(source);
    }

    pub(crate) fn revision(&self) -> u64 {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .revision
    }

    /// One tray request releases retained sessions at the next unprotected
    /// worker boundary. The caller never touches the runner or waits for it.
    pub(crate) fn request_early_release(&self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.loaded_sessions.is_none() && state.active.is_none() && state.queued.is_empty() {
            return;
        }
        state.early_release = true;
        drop(state);
        self.shared.changed.notify_one();
    }

    /// A completed display unit changed while AI colorization was enabled.
    /// This is an activity message, never a request to load or infer. Its event
    /// time is consumed by the worker, the sole writer of the retention clock.
    pub(crate) fn note_display_activity(&self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(test)]
        {
            state.display_activity_calls += 1;
        }
        if state.shutdown
            || !matches!(&state.admission, Admission::Accepting(_))
            || state.loaded_sessions.is_none()
        {
            return;
        }
        state.display_activity_at = Some(Instant::now());
        // Inference will consume the message on its way back, and an export
        // lease already prevents expiry. Only a possible deadline wait needs
        // waking. The queue lock makes publishing and Condvar::wait atomic.
        let wake = state.active.is_none() && state.queued.is_empty() && state.export_leases == 0;
        drop(state);
        if wake {
            self.shared.changed.notify_one();
        }
    }

    #[cfg(test)]
    pub(crate) fn display_activity_calls_for_test(&self) -> usize {
        self.shared.state.lock().unwrap().display_activity_calls
    }

    pub(crate) fn is_loading_sessions(&self) -> bool {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .loading_sessions
    }

    #[cfg(test)]
    pub(crate) fn set_loading_sessions_for_test(&self, loading: bool) {
        set_loading_sessions(&self.shared, loading);
    }

    pub(crate) fn admission(&self) -> Admission {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .admission
            .clone()
    }

    pub(crate) fn admission_snapshot(&self) -> (Admission, u64) {
        let state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        (state.admission.clone(), state.revision)
    }

    /// Export-worker-only. Admission is the sole owner of Checking completion;
    /// return its kind and revision at the same queue-lock boundary. A raw
    /// cancellation flag cannot wake a Condvar, so observe it with the same
    /// bounded wait used by tickets. Cancellation never changes admission.
    pub(crate) fn wait_admission_blocking(
        &self,
        cancel: &AtomicBool,
    ) -> Result<(Admission, u64), WaitCancelled> {
        self.wait_admission_with(cancel, || {})
    }

    #[cfg(test)]
    pub(crate) fn observe_admission_wait_for_test(&self, observer: std::sync::mpsc::Sender<()>) {
        self.shared.state.lock().unwrap().admission_wait_observer = Some(observer);
    }

    fn wait_admission_with(
        &self,
        cancel: &AtomicBool,
        mut before_wait: impl FnMut(),
    ) -> Result<(Admission, u64), WaitCancelled> {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err(WaitCancelled);
            }
            if state.admission != Admission::Closed(ClosedReason::Checking) {
                return Ok((state.admission.clone(), state.revision));
            }
            before_wait();
            #[cfg(test)]
            if let Some(observer) = &state.admission_wait_observer {
                let _ = observer.send(());
            }
            state = self
                .shared
                .changed
                .wait_timeout(state, Duration::from_millis(25))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// Acquire before the operation's first submit. Retention becomes effective
    /// immediately under the same mutex as the worker's release decision.
    pub(crate) fn export_lease(&self) -> ExportLease {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.export_leases = state
            .export_leases
            .checked_add(1)
            .expect("Sana export lease count exhausted");
        drop(state);
        self.shared.changed.notify_one();
        ExportLease {
            shared: Arc::clone(&self.shared),
        }
    }

    #[cfg(test)]
    pub(crate) fn export_lease_count_for_test(&self) -> usize {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .export_leases
    }

    pub(crate) fn install_diagnostic_checkpoint(&self, publisher: CheckpointPublisher) {
        *self
            .shared
            .diagnostic_checkpoint
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(publisher);
    }

    /// Publish the stop before draining queues, then request active cancellation.
    /// Does not wait on the UI thread. pending_count()/the activity counter stay
    /// nonzero until the worker has reached a step boundary and finished; an
    /// off-UI barrier can use wait_idle_blocking to wait for that third phase.
    pub(crate) fn set_admission(&self, admission: Admission) {
        let (slots, effective, revision) = {
            let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            // A failed DirectML load is process-lifetime terminal, regardless of
            // an App frame that was derived just before the failure publication.
            if matches!(
                state.admission,
                Admission::Closed(ClosedReason::DirectMlUnavailable(_))
            ) || state.shutdown
                || state.admission == admission
            {
                return;
            }
            transition(&mut state, admission)
        };
        publish_cancelled(slots, &effective);
        admission_event(self.shared.model_id(), &effective, revision.0, revision.1);
        self.shared.changed.notify_all();
    }

    /// UI-safe best-effort lookup; never waits on a contended queue lock.
    pub(crate) fn lookup_memory(&self, key: AiColorizeKey) -> Option<Arc<AiColorizeResult>> {
        self.lookup_memory_with_priority(key, None)
    }

    pub(crate) fn lookup_memory_with_priority(
        &self,
        key: AiColorizeKey,
        priority: Option<&SubscriptionPriority>,
    ) -> Option<Arc<AiColorizeResult>> {
        let result = {
            let mut state = self.shared.state.try_lock().ok()?;
            memory_get(&mut state, key)
        };
        if result.is_some() {
            if let Some(priority) = priority {
                priority.record_source(key, "memory", 0);
            }
            cache_event_for(self.shared.model_id(), key, "memory", 0, priority);
        }
        result
    }

    #[cfg(test)]
    pub(crate) fn seed_memory_for_test(&self, key: AiColorizeKey, result: Arc<AiColorizeResult>) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        memory_put(&mut state, key, result);
    }

    /// Worker-only: reads/decompresses a lossless WebP and publishes it to the
    /// reuse LRU. Never call this from an egui/UI thread.
    pub(crate) fn lookup_disk(&self, key: AiColorizeKey) -> Option<Arc<AiColorizeResult>> {
        self.lookup_disk_with_priority(key, None)
    }

    pub(crate) fn lookup_disk_with_priority(
        &self,
        key: AiColorizeKey,
        priority: Option<&SubscriptionPriority>,
    ) -> Option<Arc<AiColorizeResult>> {
        let result = self.shared.disk.as_ref()?.lookup(key).map(Arc::new);
        if let Some(result) = &result {
            let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            memory_put(&mut state, key, Arc::clone(result));
        }
        if result.is_some() {
            if let Some(priority) = priority {
                priority.record_source(key, "disk", 0);
            }
        }
        cache_event_for(
            self.shared.model_id(),
            key,
            if result.is_some() { "disk" } else { "miss" },
            0,
            priority,
        );
        result
    }

    pub(crate) fn priority_owner(&self, priority: Priority) -> SubscriptionPriority {
        let owner = SubscriptionPriority::from(priority);
        owner.bind(&self.shared);
        owner
    }

    /// Initialize the plan's existing owner before associating it with this service.
    /// Keeping its identity preserves all clones held by prepared workers and entries.
    /// Called before publication: this must neither lock nor wake the service queue.
    pub(crate) fn bind_plan_priority(
        &self,
        owner: &SubscriptionPriority,
        display: Option<DisplayPriority>,
    ) {
        assert!(
            owner.0.service.get().is_none(),
            "plan priority must be initialized before publication"
        );
        if let Some(display) = display {
            owner.set_display(display);
        }
        owner.bind(&self.shared);
    }

    /// Publish a context's entire display unit at the worker's selection boundary.
    /// Unbound job owners and diagnostic owners may be included before submit.
    pub(crate) fn set_subscription_priorities(
        &self,
        updates: &[(&SubscriptionPriority, Option<DisplayPriority>)],
    ) -> usize {
        self.set_subscription_priorities_with(updates, |_| {})
    }

    fn set_subscription_priorities_with(
        &self,
        updates: &[(&SubscriptionPriority, Option<DisplayPriority>)],
        mut after_update: impl FnMut(usize),
    ) -> usize {
        let state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut changed = 0;
        for (index, (owner, display)) in updates.iter().enumerate() {
            if let PriorityOwner::Scheduling(order) = &owner.0.priority {
                if let Some(bound) = owner.0.service.get() {
                    assert!(
                        bound.ptr_eq(&Arc::downgrade(&self.shared)),
                        "a display unit belongs to one Sana service"
                    );
                }
                changed += usize::from(SubscriptionPriority::update(
                    order,
                    if display.is_some() {
                        Priority::Display
                    } else {
                        Priority::Background
                    },
                    *display,
                ));
            }
            after_update(index);
        }
        drop(state);
        // Telemetry never owns the queue lock or changes scheduling values.
        if crate::perf::is_enabled() {
            for (owner, display) in updates {
                if let Some(trace) = owner.0.trace.get() {
                    trace.display(display.is_some(), Instant::now());
                }
            }
        }
        if changed > 0 {
            #[cfg(test)]
            self.shared
                .priority_notifications
                .fetch_add(1, Ordering::Relaxed);
            self.shared.changed.notify_one();
        }
        changed
    }

    pub(crate) fn submit(
        &self,
        key: AiColorizeKey,
        input: Arc<SanaInput>,
        tags: AiColorizeTags,
        priority: impl Into<SubscriptionPriority>,
        waker: Option<Waker>,
    ) -> AiColorizeTicket {
        assert_eq!(input.kind, self.shared.kind, "input belongs to this model");
        let priority = priority.into();
        priority.bind(&self.shared);
        let slot = TicketSlot::new(waker, priority);
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut ticket = AiColorizeTicket {
            slot: Arc::clone(&slot),
            request_id: 0,
        };
        // Admission precedes reuse: a late worker cannot bypass a Remote stop
        // by hitting memory, and all stopped submissions have one meaning.
        let immediate = if !matches!(state.admission, Admission::Accepting(_)) {
            Some(TicketState::Rejected(state.admission.clone()))
        } else if let Some(reason) = state.failed.get(&key) {
            Some(TicketState::Failed(reason.clone()))
        } else {
            memory_get(&mut state, key).map(TicketState::Ready)
        };
        if let Some(immediate) = immediate {
            let memory_hit = matches!(immediate, TicketState::Ready(_));
            drop(state);
            slot.priority
                .record_submit(self.shared.model_id(), key, ticket.request_id, false);
            if memory_hit {
                slot.priority
                    .record_source(key, "memory", ticket.request_id);
            }
            slot.complete(immediate);
            if memory_hit {
                cache_event_for(
                    self.shared.model_id(),
                    key,
                    "memory",
                    ticket.request_id,
                    Some(&slot.priority),
                );
            }
            return ticket;
        }
        // An abandoned active request can never be revived by a later submit.
        if let Some(active) = &mut state.active
            && active.key == key
            && matches!(active.stop, RunStop::Live)
        {
            if has_subscribers(&active.subscribers) {
                active.subscribers.push(Arc::downgrade(&slot));
                ticket.request_id = active.id;
                slot.priority
                    .record_submit(self.shared.model_id(), key, ticket.request_id, true);
                return ticket;
            }
            active.stop = RunStop::NoSubscribers;
        }
        for request in &mut state.queued {
            if request.key == key && has_subscribers(&request.subscribers) {
                request.subscribers.push(Arc::downgrade(&slot));
                ticket.request_id = request.id;
                slot.priority
                    .record_submit(self.shared.model_id(), key, ticket.request_id, true);
                return ticket;
            }
        }
        state.next_id = state
            .next_id
            .checked_add(1)
            .expect("Sana request ID exhausted");
        ticket.request_id = state.next_id;
        let request = Request {
            id: ticket.request_id,
            key,
            input,
            tags: if self.shared.kind == AiColorizeInputKind::LightV6 {
                AiColorizeTags::default()
            } else {
                tags
            },
            subscribers: vec![Arc::downgrade(&slot)],
        };
        state.queued.push_back(request);
        // Publish correlation before waking the worker. Page identity is only
        // diagnostic metadata on each subscription, never a queue predicate.
        slot.priority
            .record_submit(self.shared.model_id(), key, ticket.request_id, false);
        drop(state);
        self.shared.changed.notify_one();
        ticket
    }

    /// Includes the cancelled active request until it exits the runner. Remote
    /// observes this count alongside the shared activity lease.
    pub(crate) fn pending_count(&self) -> usize {
        let state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.queued.len() + usize::from(state.active.is_some())
    }

    #[cfg(test)]
    pub(crate) fn active_key_for_test(&self) -> Option<AiColorizeKey> {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active
            .as_ref()
            .map(|active| active.key)
    }

    /// Off-UI barrier wait; it never holds a lock needed by a running inference.
    pub(crate) fn wait_idle_blocking(&self, cancel: &AtomicBool) -> bool {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        while state.active.is_some() || !state.queued.is_empty() {
            if cancel.load(Ordering::Acquire) {
                return false;
            }
            state = self
                .shared
                .changed
                .wait_timeout(state, Duration::from_millis(25))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        !cancel.load(Ordering::Acquire)
    }

    /// App teardown explicitly closes the worker even while export operations
    /// retain service Arcs. Never wait for those operations or join on the UI.
    pub(crate) fn shutdown(&self) {
        let (slots, admission) = {
            let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.shutdown {
                return;
            }
            state.shutdown = true;
            let (slots, admission, _) =
                transition(&mut state, Admission::Closed(ClosedReason::Shutdown));
            (slots, admission)
        };
        publish_cancelled(slots, &admission);
        self.shared.changed.notify_all(); // No UI join; worker releases sessions itself.
    }
}

impl Drop for SanaColorizeService {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// App state-transition fixtures use an independent slot, so the test controls
/// the exact publication boundary without starting inference or accessing files.
#[cfg(test)]
pub(crate) fn test_ticket_for_test(
    state: TicketState,
) -> (Arc<SanaColorizeService>, AiColorizeTicket) {
    test_ticket_for_kind_for_test(state, AiColorizeInputKind::Sana)
}

#[cfg(test)]
pub(crate) fn test_ticket_for_kind_for_test(
    state: TicketState,
    kind: AiColorizeInputKind,
) -> (Arc<SanaColorizeService>, AiColorizeTicket) {
    struct IdleRunner;
    impl SanaRunner for IdleRunner {
        fn load_sessions(&mut self, _: &Path) -> Result<(), SessionLoadError> {
            Ok(())
        }
        fn release_sessions(&mut self) {}
        fn infer(
            &mut self,
            _: &SanaInput,
            _: AiColorizeTags,
            _: &mut dyn FnMut() -> bool,
        ) -> Result<Option<AiColorizeResult>, SanaInferError> {
            Err(SanaInferError {
                reason: "state-transition fixture does not infer".into(),
                device_lost: false,
            })
        }
    }
    let service = Arc::new(
        SanaColorizeService::with_runner_for_kind(
            Box::new(IdleRunner),
            None,
            Arc::new(AtomicUsize::new(0)),
            SANA_SESSION_IDLE_RELEASE,
            kind,
        )
        .expect("test worker"),
    );
    service.set_admission(Admission::Accepting(PathBuf::from(
        "ai-colorize-test-models",
    )));
    let ticket = test_ticket_in_service_for_test(&service, state);
    (service, ticket)
}

#[cfg(test)]
pub(crate) fn test_ticket_in_service_for_test(
    service: &SanaColorizeService,
    state: TicketState,
) -> AiColorizeTicket {
    let slot = TicketSlot::new(None, service.priority_owner(Priority::Background));
    if !matches!(state, TicketState::Waiting) {
        slot.complete(state);
    }
    AiColorizeTicket {
        slot,
        request_id: 0,
    }
}

#[cfg(test)]
pub(crate) fn ready_for_test(
    result: AiColorizeResult,
) -> (Arc<SanaColorizeService>, AiColorizeTicket) {
    test_ticket_for_test(TicketState::Ready(Arc::new(result)))
}

/// Integration fixtures hold a real active request and its queued siblings at
/// an inference boundary, without ORT, a GPU, files, or sleeps.
#[cfg(test)]
pub(crate) fn gated_service_for_test() -> (
    Arc<SanaColorizeService>,
    std::sync::mpsc::Receiver<()>,
    std::sync::mpsc::Sender<()>,
) {
    gated_service_for_kind_for_test(AiColorizeInputKind::Sana)
}

#[cfg(test)]
pub(crate) fn gated_service_for_kind_for_test(
    kind: AiColorizeInputKind,
) -> (
    Arc<SanaColorizeService>,
    std::sync::mpsc::Receiver<()>,
    std::sync::mpsc::Sender<()>,
) {
    struct GatedRunner {
        entered: std::sync::mpsc::Sender<()>,
        resume: std::sync::mpsc::Receiver<()>,
    }
    impl SanaRunner for GatedRunner {
        fn load_sessions(&mut self, _: &Path) -> Result<(), SessionLoadError> {
            Ok(())
        }
        fn release_sessions(&mut self) {}
        fn infer(
            &mut self,
            input: &SanaInput,
            _: AiColorizeTags,
            cancelled: &mut dyn FnMut() -> bool,
        ) -> Result<Option<AiColorizeResult>, SanaInferError> {
            self.entered.send(()).unwrap();
            self.resume
                .recv_timeout(Duration::from_secs(10))
                .expect("test inference boundary released");
            Ok((!cancelled()).then(|| AiColorizeResult {
                w: input.w,
                h: input.h,
                rgb: vec![input.luma[0]; input.w * input.h * 3],
            }))
        }
    }
    let (entered, entered_rx) = std::sync::mpsc::channel();
    let (resume, resume_rx) = std::sync::mpsc::channel();
    let service = SanaColorizeService::with_runner_for_kind(
        Box::new(GatedRunner {
            entered,
            resume: resume_rx,
        }),
        None,
        Arc::new(AtomicUsize::new(0)),
        SANA_SESSION_IDLE_RELEASE,
        kind,
    )
    .expect("test worker");
    (Arc::new(service), entered_rx, resume)
}

type Transition = (Vec<Weak<TicketSlot>>, Admission, (u64, usize));

/// Clear a one-shot request at the same queue-lock boundary that removes its
/// last target; a subsequent submit must never inherit an empty request's flag.
fn clear_empty_early_release(state: &mut State) {
    if state.loaded_sessions.is_none() && state.active.is_none() && state.queued.is_empty() {
        state.early_release = false;
    }
}

fn transition(state: &mut State, admission: Admission) -> Transition {
    state.admission = admission.clone(); // Reject submissions before touching work.
    state.revision = state
        .revision
        .checked_add(1)
        .expect("Sana admission revision exhausted");
    let cancelled = state.queued.len() + usize::from(state.active.is_some());
    let mut slots = Vec::new();
    for request in state.queued.drain(..) {
        for slot in request.subscribers.iter().filter_map(Weak::upgrade) {
            slot.publish_terminal(TicketState::Cancelled(admission.clone()));
        }
        slots.extend(request.subscribers);
    }
    if let Some(active) = &mut state.active
        && matches!(active.stop, RunStop::Live)
    {
        active.stop = RunStop::Admission(admission.clone());
    }
    clear_empty_early_release(state);
    (slots, admission, (state.revision, cancelled))
}

fn publish_cancelled(slots: Vec<Weak<TicketSlot>>, admission: &Admission) {
    for slot in slots.into_iter().filter_map(|s| s.upgrade()) {
        // Queue transitions may already have published under the queue lock;
        // repaint callbacks always run after that lock is released.
        slot.publish_terminal(TicketState::Cancelled(admission.clone()));
        slot.wake();
    }
}

struct WorkerExitGuard(Arc<Shared>);

impl Drop for WorkerExitGuard {
    fn drop(&mut self) {
        let admission = Admission::Closed(ClosedReason::WorkerStopped);
        let (slots, (revision, cancelled)) = {
            let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
            state.loading_sessions = false;
            state.loaded_sessions = None;
            state.early_release = false;
            state.display_activity_at = None;
            state.shutdown = true; // A stopped worker is never restarted or reopened.
            let (mut slots, _, stamp) = transition(&mut state, admission.clone());
            if let Some(active) = state.active.take() {
                // Worker exit changes admission, so cancel rather than blame the model.
                for slot in active.subscribers.iter().filter_map(Weak::upgrade) {
                    slot.publish_terminal(TicketState::Cancelled(admission.clone()));
                }
                slots.extend(active.subscribers);
            }
            clear_empty_early_release(&mut state);
            state.worker_exited = true;
            (slots, stamp)
        };
        self.0.changed.notify_all();
        admission_event(self.0.model_id(), &admission, revision, cancelled);
        crate::log!(
            "[AI colorize] worker stopped (panic={})",
            std::thread::panicking()
        );
        publish_cancelled(slots, &admission);
    }
}

/// Loading is worker-owned; publish both edges through the same subscriber
/// wakers as terminal results, always outside the queue mutex.
struct SessionLoadingGuard(Arc<Shared>);

impl SessionLoadingGuard {
    fn new(shared: &Arc<Shared>) -> Self {
        set_loading_sessions(shared, true);
        Self(Arc::clone(shared))
    }
}

impl Drop for SessionLoadingGuard {
    fn drop(&mut self) {
        set_loading_sessions(&self.0, false);
    }
}

fn set_loading_sessions(shared: &Shared, loading: bool) {
    let subscribers = {
        let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.loading_sessions == loading {
            return;
        }
        state.loading_sessions = loading;
        state
            .active
            .as_ref()
            .map(|active| active.subscribers.clone())
    };
    for slot in subscribers
        .into_iter()
        .flatten()
        .filter_map(|slot| slot.upgrade())
    {
        slot.wake();
    }
}

fn has_subscribers(subscribers: &[Weak<TicketSlot>]) -> bool {
    subscribers.iter().any(|slot| slot.strong_count() != 0)
}

/// One pass over requests and their live subscriptions. Queue order never
/// changes: newest display unit wins, then earliest reading rank. Exact ties
/// and Background requests retain submit FIFO.
fn pop_next(
    state: &mut State,
    record_counts: bool,
) -> Option<(Request, Priority, Option<(usize, usize)>)> {
    let mut selected: Option<(usize, Option<DisplayPriority>)> = None;
    let mut counts = record_counts.then_some((0_usize, 0_usize));
    let mut index = 0;
    state.queued.retain(|request| {
        let mut alive = false;
        let mut display_order = None;
        for slot in request.subscribers.iter().filter_map(Weak::upgrade) {
            alive = true;
            display_order = display_order.max(slot.priority.display_priority());
        }
        if !alive {
            return false;
        }
        if let Some((display, background)) = &mut counts {
            if display_order.is_some() {
                *display += 1;
            } else {
                *background += 1;
            }
        }
        if selected.is_none_or(|(_, selected_order)| display_order > selected_order) {
            selected = Some((index, display_order));
        }
        index += 1;
        true
    });
    let Some((index, display_order)) = selected else {
        clear_empty_early_release(state);
        return None;
    };
    let priority = if display_order.is_some() {
        Priority::Display
    } else {
        Priority::Background
    };
    if let Some((display, background)) = &mut counts {
        if priority == Priority::Display {
            *display -= 1;
        } else {
            *background -= 1;
        }
    }
    state
        .queued
        .remove(index)
        .map(|request| (request, priority, counts))
}

fn memory_get(state: &mut State, key: AiColorizeKey) -> Option<Arc<AiColorizeResult>> {
    let index = state.memory.iter().position(|(k, _)| *k == key)?;
    let entry = state.memory.remove(index)?;
    let result = Arc::clone(&entry.1);
    state.memory.push_back(entry);
    Some(result)
}

fn memory_put(state: &mut State, key: AiColorizeKey, result: Arc<AiColorizeResult>) {
    state.memory.retain(|(k, _)| *k != key);
    state.memory.push_back((key, result));
    while state.memory.len() > MEMORY_CAPACITY {
        state.memory.pop_front();
    }
}

fn cancelled(shared: &Shared, id: u64) -> bool {
    let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
    let Some(active) = &mut state.active else {
        return true;
    };
    if active.id != id || !matches!(active.stop, RunStop::Live) {
        return true;
    }
    if !has_subscribers(&active.subscribers) {
        // Latch under the same lock as submit. Coalescing can never resurrect a
        // request after the cancellation boundary committed to abandoning it.
        active.stop = RunStop::NoSubscribers;
        return true;
    }
    false
}

fn cache_event_for(
    model: &'static str,
    key: AiColorizeKey,
    source: &'static str,
    request_id: u64,
    priority: Option<&SubscriptionPriority>,
) {
    if crate::perf::is_enabled() {
        let mut fields = priority
            .map(SubscriptionPriority::perf_fields)
            .unwrap_or_default();
        fields.retain(|(name, _)| *name != "request_id");
        fields.push(("request_id", crate::perf_value!(request_id)));
        fields.push(("source", crate::perf_value!(source)));
        fields.push(("model", crate::perf_value!(model)));
        crate::perf_event!(
            "ai_colorize",
            "cache",
            optional_key = Some(&key.hex()),
            seq = 0,
            mimageviewer_safe_log::SafeFields::from_pairs(fields)
        );
    }
}

fn admission_event(model: &str, admission: &Admission, revision: u64, cancelled: usize) {
    if !crate::perf::is_enabled() {
        return;
    }
    crate::perf_event!(
        "ai_colorize",
        "admission",
        seq = 0,
        {
            "model": model,
            "state": admission,
            "reason": admission.log_reason(),
            "revision": revision,
            "cancelled": cancelled,
        },
    );
}

fn diagnostic_stage(stage: JobStage, inferred: bool, backend: DiagnosticBackend) {
    crate::ai::diagnostic_observation::publish(JobUpdate {
        stage,
        backend: (inferred || stage == JobStage::ModelLoad).then_some(backend),
        ..JobUpdate::default()
    });
}

struct LoadedSessions {
    model_dir: PathBuf,
    idle_since: Instant,
}

/// The release decision and Condvar deadline share the same protection rules.
fn session_idle_timeout(state: &State, now: Instant, idle_release: Duration) -> Option<Duration> {
    let sessions = state.loaded_sessions.as_ref()?;
    if state.active.is_some() || state.export_leases != 0 || !state.queued.is_empty() {
        return None;
    }
    Some(if state.early_release {
        Duration::ZERO
    } else {
        idle_release.saturating_sub(now.saturating_duration_since(sessions.idle_since))
    })
}

fn run(shared: Arc<Shared>, mut runner: Box<dyn SanaRunner>, idle_release: Duration) {
    // The runner and its retention clock are worker-owned. The descriptor is
    // under the queue lock so display activity cannot race a release decision.
    let backend = runner.diagnostic_backend();
    let mut idle = crate::perf::is_enabled().then(super::telemetry::WorkerIdle::default);
    loop {
        let (request, model_dir, priority, queued_counts) = {
            let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(at) = state.display_activity_at.take()
                    && let Some(sessions) = state.loaded_sessions.as_mut()
                {
                    // A message during inference must not rewind its later end.
                    sessions.idle_since = sessions.idle_since.max(at);
                }
                let release_reason = state.loaded_sessions.as_ref().and_then(|sessions| {
                    if state.shutdown {
                        Some("shutdown")
                    } else if matches!(&state.admission, Admission::Closed(_)) {
                        Some("closed")
                    } else if matches!(&state.admission, Admission::Accepting(root) if root != &sessions.model_dir) {
                        Some("pack_changed")
                    } else if session_idle_timeout(&state, Instant::now(), idle_release)
                        == Some(Duration::ZERO)
                    {
                        Some(if state.early_release { "tray" } else { "idle_timeout" })
                    } else {
                        None
                    }
                });
                if let Some(reason) = release_reason {
                    if crate::perf::is_enabled() {
                        if let Some(idle) = &mut idle {
                            idle.end(
                                Instant::now(),
                                if state.shutdown {
                                    "shutdown"
                                } else {
                                    "release"
                                },
                                None,
                                super::telemetry::emit,
                            );
                        }
                        crate::perf_event!(
                            "ai_colorize",
                            "session_release",
                            seq = 0,
                            {
                                "reason": reason,
                                "model": shared.model_id(),
                            },
                        );
                    }
                    state.loaded_sessions = None;
                    state.early_release = false;
                    drop(state);
                    runner.release_sessions();
                    if let Some(reason) = match reason {
                        "tray" => Some("tray"),
                        "idle_timeout" => Some("idle_60sec"),
                        _ => None,
                    } {
                        crate::log!(
                            "[AI] idle release: reason={reason} models=[{}] external=0 trt_worker=false",
                            shared.model_id()
                        );
                    }
                    state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                }
                if state.shutdown {
                    return;
                }
                let queued_before = state.queued.len();
                if let Some((request, priority, queued_counts)) =
                    pop_next(&mut state, crate::perf::is_enabled())
                {
                    let Admission::Accepting(model_dir) = &state.admission else {
                        unreachable!("only accepting admission retains queued requests");
                    };
                    let model_dir = model_dir.clone();
                    if let Some(idle) = &mut idle {
                        idle.end(
                            Instant::now(),
                            "request",
                            Some(request.id),
                            super::telemetry::emit,
                        );
                    }
                    state.active = Some(Active {
                        id: request.id,
                        key: request.key,
                        subscribers: request.subscribers.clone(),
                        stop: RunStop::Live,
                    });
                    break (request, model_dir, priority, queued_counts);
                }
                if queued_before != state.queued.len() {
                    shared.changed.notify_all();
                }
                if state.loaded_sessions.is_some() {
                    if let Some(idle) = &mut idle {
                        idle.begin(Instant::now(), super::telemetry::emit);
                    }
                }
                clear_empty_early_release(&mut state);
                let timeout = session_idle_timeout(&state, Instant::now(), idle_release);
                #[cfg(test)]
                if let Some(observer) = &state.wait_observer {
                    let _ = observer.send(WorkerWaitObservation {
                        timeout,
                        idle_since: state
                            .loaded_sessions
                            .as_ref()
                            .map(|sessions| sessions.idle_since),
                        revision: state.revision,
                    });
                }
                state = if let Some(timeout) = timeout {
                    shared
                        .changed
                        .wait_timeout(state, timeout)
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                } else {
                    shared
                        .changed
                        .wait(state)
                        .unwrap_or_else(|e| e.into_inner())
                };
            }
        };
        let mut activity = crate::LocalAiActivityLease::new(Arc::clone(&shared.activity));
        if let Some(source) = shared.idle_activity.get() {
            activity.attach_idle_activity(source);
        }
        let diagnostic_cancel = Arc::new(AtomicBool::new(false));
        let diagnostic_job = shared
            .diagnostic_checkpoint
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|publisher| {
                publisher.begin_ai_colorize_job_for_model(
                    request.id,
                    [request.input.w, request.input.h],
                    Arc::clone(&diagnostic_cancel),
                    match shared.kind {
                        AiColorizeInputKind::Sana => crate::previous_run_diagnostics::checkpoint::DiagnosticModel::SanaColorize,
                        AiColorizeInputKind::LightV6 => crate::previous_run_diagnostics::checkpoint::DiagnosticModel::LightV6Colorize,
                    },
                )
            });
        let _diagnostic_scope = crate::ai::diagnostic_observation::enter(diagnostic_job);
        let mut check_cancel = || {
            let stop = cancelled(&shared, request.id);
            diagnostic_cancel.store(stop, Ordering::Release);
            stop
        };
        // No native/runtime/I/O access for an already abandoned request.
        let mut provider_failure = None;
        let mut model_failure = None;
        let mut inferred = false;
        let mut inference_ms = 0.0;
        let mut inference_steps = (0, 0);
        let result = if check_cancel() {
            Ok(None)
        } else if let Some(result) = shared.disk.as_ref().and_then(|d| d.lookup(request.key)) {
            cache_event_for(shared.model_id(), request.key, "disk", request.id, None);
            Ok(Some(result))
        } else {
            cache_event_for(shared.model_id(), request.key, "miss", request.id, None);
            let needs_load = {
                let state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                state.loaded_sessions.is_none()
            };
            if needs_load {
                diagnostic_stage(JobStage::ModelLoad, false, backend);
                let load_started = Instant::now();
                let loading = SessionLoadingGuard::new(&shared);
                let load = runner.load_sessions(&model_dir);
                drop(loading);
                if crate::perf::is_enabled() {
                    crate::perf_event!(
                        "ai_colorize",
                        "session_load",
                        optional_key = Some(&request.key.hex()),
                        seq = 0,
                        {
                            "request_id": request.id,
                            "ms": (load_started.elapsed().as_secs_f64() * 1000.0),
                            "success": load.is_ok(),
                            "includes_warmup": (shared.kind == AiColorizeInputKind::Sana),
                            "model": shared.model_id(),
                        },
                    );
                }
                match load {
                    Ok(()) => {
                        shared
                            .state
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .loaded_sessions = Some(LoadedSessions {
                            model_dir,
                            // Cancellation during setup may prevent a first infer.
                            // Such an abandoned load still gets only one idle grace.
                            idle_since: Instant::now(),
                        })
                    }
                    Err(SessionLoadError::DirectMlUnavailable(reason)) => {
                        crate::log!("[AI colorize] DirectML session load failed: {reason}");
                        provider_failure = Some(reason);
                    }
                    Err(SessionLoadError::Failed(reason)) => model_failure = Some(reason),
                }
            }
            if let Some(reason) = model_failure {
                Err(reason)
            } else if provider_failure.is_some() || check_cancel() {
                Ok(None)
            } else {
                inferred = true;
                diagnostic_stage(JobStage::Inference, true, backend);
                let started = Instant::now();
                let result = runner.infer(&request.input, request.tags, &mut check_cancel);
                let finished_at = Instant::now();
                if crate::perf::is_enabled() {
                    // Releasing the runner also drops its completed step counts.
                    inference_steps = runner.step_counts();
                }
                let device_lost = result.as_ref().is_err_and(|error| error.device_lost);
                {
                    let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                    if device_lost {
                        state.loaded_sessions = None;
                        state.early_release = false;
                    } else {
                        state
                            .loaded_sessions
                            .as_mut()
                            .expect("inference requires loaded sessions")
                            .idle_since = finished_at;
                    }
                }
                // The worker owns the sessions even if admission or subscribers
                // changed during inference. Release before resolving RunStop.
                if device_lost {
                    runner.release_sessions();
                    crate::log!("[AI colorize] device lost during inference: sessions released");
                }
                inference_ms = finished_at.duration_since(started).as_secs_f64() * 1000.0;
                result.map_err(|error| error.reason)
            }
        };
        if inferred && crate::perf::is_enabled() {
            let (full, skipped) = inference_steps;
            let (queued_display, queued_background) = queued_counts.unwrap_or_default();
            crate::perf_event!(
                "ai_colorize",
                "infer",
                optional_key = Some(&request.key.hex()),
                seq = 0,
                {
                    "w": request.input.w,
                    "h": request.input.h,
                    "model": shared.model_id(),
                    "full_steps": full,
                    "skipped_steps": skipped,
                    "ms": inference_ms,
                    "priority": priority.label(),
                    "display": (priority == Priority::Display),
                    "request_id": request.id,
                    "queued_display": queued_display,
                    "queued_background": queued_background,
                },
            );
        }
        diagnostic_stage(JobStage::ResultWaiting, inferred, backend);
        // Store before terminal publication, without holding the queue mutex.
        // A concurrent stop is resolved below; reusable content is admission independent.
        if let Ok(Some(result)) = &result
            && inferred
            && !check_cancel()
            && let Some(disk) = &shared.disk
        {
            disk.store(request.key, result);
        }
        let (slots, terminal, admission_cancel) = {
            let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            let admission_cancel = provider_failure.map(|reason| {
                transition(
                    &mut state,
                    Admission::Closed(ClosedReason::DirectMlUnavailable(reason)),
                )
            });
            let (stop, slots) = {
                let active = state
                    .active
                    .as_mut()
                    .expect("single worker owns active request");
                (
                    std::mem::replace(&mut active.stop, RunStop::Publishing),
                    active.subscribers.clone(),
                )
            };
            let terminal = match stop {
                RunStop::Admission(reason) => Some(TicketState::Cancelled(reason)),
                RunStop::NoSubscribers => None,
                RunStop::Publishing => unreachable!("one publication per request"),
                RunStop::Live => match result {
                    Ok(Some(result)) => {
                        let result = Arc::new(result);
                        memory_put(&mut state, request.key, Arc::clone(&result));
                        Some(TicketState::Ready(result))
                    }
                    Ok(None) => None, // No subscribers is cancellation, never failure.
                    Err(reason) => {
                        crate::log!("[AI colorize] inference failed: {reason}");
                        state.failed.insert(request.key, reason.clone());
                        Some(TicketState::Failed(reason))
                    }
                },
            };
            (slots, terminal, admission_cancel)
        };
        if let Some((slots, admission, (revision, count))) = admission_cancel {
            publish_cancelled(slots, &admission);
            admission_event(shared.model_id(), &admission, revision, count);
        }
        let terminal_stage = match &terminal {
            Some(TicketState::Ready(_)) => JobStage::Completed,
            Some(TicketState::Failed(_)) => JobStage::Failed,
            _ => {
                diagnostic_cancel.store(true, Ordering::Release);
                JobStage::Discarded
            }
        };
        if let Some(terminal) = terminal {
            for slot in slots.into_iter().filter_map(|s| s.upgrade()) {
                if matches!(&terminal, TicketState::Ready(_)) {
                    slot.priority.record_source(
                        request.key,
                        if inferred { "infer" } else { "disk" },
                        request.id,
                    );
                }
                slot.complete(terminal.clone());
            }
        }
        diagnostic_stage(terminal_stage, inferred, backend);
        drop(activity);
        let _active_cleared_gate = {
            let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            state.active = None;
            clear_empty_early_release(&mut state);
            #[cfg(test)]
            {
                state.active_cleared_gate.take()
            }
        };
        shared.changed.notify_all();
        #[cfg(test)]
        if let Some((entered, resume)) = _active_cleared_gate {
            let _ = entered.send(());
            resume
                .recv_timeout(Duration::from_secs(10))
                .expect("active-cleared test gate resumed");
        }
    }
}

#[cfg(test)]
#[path = "service_tests.rs"]
mod sana_colorize_service_tests;

#[cfg(test)]
mod ai_colorize_v6_plan_priority_tests {
    use super::*;

    #[test]
    fn ai_colorize_v6_initial_plan_priority_never_locks_or_wakes_the_queue() {
        for kind in [AiColorizeInputKind::Sana, AiColorizeInputKind::LightV6] {
            let (service, _) = test_ticket_for_kind_for_test(TicketState::Waiting, kind);
            let display = DisplayPriority {
                generation: next_display_generation(),
                rank: 1,
            };
            let guard = service.shared.state.lock().unwrap();
            let (done, completed) = std::sync::mpsc::channel();
            let creating_service = Arc::clone(&service);
            let original = SubscriptionPriority::from(Priority::Background);
            let initializing = original.clone();
            let creator = std::thread::spawn(move || {
                creating_service.bind_plan_priority(&initializing, Some(display));
                done.send(initializing).unwrap();
            });
            let initialized = completed.recv_timeout(Duration::from_secs(5));
            drop(guard);
            creator.join().unwrap();
            let owner =
                initialized.expect("initial plan priority must not acquire the held queue lock");
            assert!(
                owner.ptr_eq(&original),
                "plan initialization must retain the owner allocation"
            );
            assert_eq!(owner.display_priority(), Some(display));
            assert!(service.owns_priority(&owner));
            assert_eq!(
                service
                    .shared
                    .priority_notifications
                    .load(Ordering::Relaxed),
                0
            );
            // Subsequent changes to a service-associated owner retain the normal wake path.
            assert!(owner.set(Priority::Background));
            assert_eq!(
                service
                    .shared
                    .priority_notifications
                    .load(Ordering::Relaxed),
                1
            );
            let (other, _) = test_ticket_for_kind_for_test(TicketState::Waiting, kind);
            let mismatch = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                owner.bind(&other.shared)
            }));
            assert!(
                mismatch.is_err(),
                "initialization must retain single-service ownership"
            );
        }
    }
}
