//! Process-wide TensorRT infer-worker lifecycle.
//!
//! The DirectML runtime, TensorRT worker process, retry policy, and UI notice have different
//! lifetimes.  This owner is the single source of truth for the worker side: every AI producer
//! asks it for a request route, while backend/pack/manual operations use explicit rearm methods.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak, mpsc};
use std::time::{Duration, Instant};

use ndarray::Array4;

use super::tensorrt_pack::{BuiltinEngineSet, PackStatus};
use super::trt_model_source::TrtModelSource;
use super::trt_worker_pool::{
    TrtInferenceResult, TrtInferenceTimings, TrtWorkerPool, WorkerStartError,
    WorkerStartFailureKind,
};
use super::{AiBackend, AiError, ModelKind};

const MAX_START_RETRIES: u32 = 1;
const MAX_INFER_DEATH_RECOVERIES: u32 = 3;
const START_RETRY_BACKOFF: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TrtLifecycleRevision(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TrtWorkerPoolId(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrtRequestedBackend {
    Local,
    TensorRt,
}

impl TrtRequestedBackend {
    fn from_backend(backend: AiBackend) -> Self {
        if backend == AiBackend::TensorRt {
            Self::TensorRt
        } else {
            Self::Local
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrtDisabledReason {
    BackendNotRequested,
    PackUnavailable(PackStatus),
    PackUninstalling,
    AppRetired,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrtLifecycleInternalFailure {
    TaskPanicked,
    ReaperUnavailable(String),
}

#[derive(Debug, Clone)]
pub enum TrtLifecycleFailure {
    Start(WorkerStartError),
    DiedDuringInfer {
        pool_id: TrtWorkerPoolId,
        detail: String,
    },
    Internal {
        kind: TrtLifecycleInternalFailure,
        detail: String,
    },
}

impl TrtLifecycleFailure {
    fn detail(&self) -> &str {
        match self {
            Self::Start(error) => &error.detail,
            Self::DiedDuringInfer { detail, .. } | Self::Internal { detail, .. } => detail,
        }
    }
}

#[derive(Debug, Clone)]
pub struct WorkerNotice {
    pub revision: TrtLifecycleRevision,
    pub kind: WorkerNoticeKind,
    pub detail: String,
}

#[cfg(test)]
impl WorkerNotice {
    pub(crate) fn for_test(kind: WorkerNoticeKind) -> Self {
        Self {
            revision: TrtLifecycleRevision(1),
            kind,
            detail: "test TensorRT notice".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerNoticeKind {
    SpawnFailed(WorkerStartFailureKind),
    DiedDuringInfer,
    LifecycleFailed,
    MangaJaNaiFallback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrtWorkerPhase {
    Disabled,
    Eligible,
    Starting,
    Attached,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrtWorkerSnapshot {
    pub revision: TrtLifecycleRevision,
    pub phase: TrtWorkerPhase,
    pack_uninstalling: bool,
}

impl TrtWorkerSnapshot {
    pub fn is_starting(self) -> bool {
        self.phase == TrtWorkerPhase::Starting
    }

    pub fn is_attached(self) -> bool {
        self.phase == TrtWorkerPhase::Attached
    }

    pub fn is_pack_uninstalling(self) -> bool {
        self.phase == TrtWorkerPhase::Disabled && self.pack_uninstalling
    }

    #[cfg(test)]
    pub(crate) fn attached_for_projection_test() -> Self {
        Self {
            revision: TrtLifecycleRevision(1),
            phase: TrtWorkerPhase::Attached,
            pack_uninstalling: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrtRouteGeneration {
    DirectMl {
        revision: TrtLifecycleRevision,
    },
    Worker {
        revision: TrtLifecycleRevision,
        pool_id: TrtWorkerPoolId,
    },
}

impl TrtRouteGeneration {
    pub fn digest_bytes(self) -> [u8; 17] {
        let (tag, revision, pool_id) = match self {
            Self::DirectMl { revision } => (0, revision.0, 0),
            Self::Worker { revision, pool_id } => (1, revision.0, pool_id.0),
        };
        let mut bytes = [0; 17];
        bytes[0] = tag;
        bytes[1..9].copy_from_slice(&revision.to_le_bytes());
        bytes[9..17].copy_from_slice(&pool_id.to_le_bytes());
        bytes
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct TrtRecoveryBudget {
    start_retries_used: u32,
    infer_death_recoveries_used: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrtStartCause {
    BackendEnabled,
    PackInstalled,
    LazyDemand,
    ManualRestart,
    StartupTransientRetry,
    InferDeathRetry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TrtStartTicket {
    revision: TrtLifecycleRevision,
    attempt_id: u64,
    requested_backend: TrtRequestedBackend,
    cause: TrtStartCause,
}

trait TrtWorkerEndpoint: Send + Sync {
    fn load_model(&self, source: &TrtModelSource) -> Result<u64, String>;
    fn infer(
        &self,
        source: &TrtModelSource,
        input: &Array4<f32>,
        output: &mut Vec<f32>,
        measure_timings: bool,
    ) -> TrtInferenceResult<String>;
    fn diagnostic_data_dir(&self) -> Result<PathBuf, String>;
    fn is_dead(&self) -> bool;
}

impl TrtWorkerEndpoint for TrtWorkerPool {
    fn load_model(&self, source: &TrtModelSource) -> Result<u64, String> {
        TrtWorkerPool::load_model(self, source)
    }

    fn infer(
        &self,
        source: &TrtModelSource,
        input: &Array4<f32>,
        output: &mut Vec<f32>,
        measure_timings: bool,
    ) -> TrtInferenceResult<String> {
        TrtWorkerPool::infer(self, source, input, output, measure_timings)
    }

    fn diagnostic_data_dir(&self) -> Result<PathBuf, String> {
        TrtWorkerPool::diagnostic_data_dir(self)
    }

    fn is_dead(&self) -> bool {
        TrtWorkerPool::is_dead(self)
    }
}

trait TrtPoolFactory: Send + Sync {
    fn pack_status(&self) -> PackStatus;
    fn builtin_engine_set(&self) -> BuiltinEngineSet;
    fn start(
        &self,
        worker_exe: Option<&Path>,
        upscale_resident_limit: Arc<AtomicU32>,
    ) -> Result<Arc<dyn TrtWorkerEndpoint>, WorkerStartError>;
}

struct RealTrtPoolFactory;

impl TrtPoolFactory for RealTrtPoolFactory {
    fn builtin_engine_set(&self) -> BuiltinEngineSet {
        BuiltinEngineSet::compute()
    }

    fn pack_status(&self) -> PackStatus {
        super::tensorrt_pack::pack_status()
    }

    fn start(
        &self,
        worker_exe: Option<&Path>,
        upscale_resident_limit: Arc<AtomicU32>,
    ) -> Result<Arc<dyn TrtWorkerEndpoint>, WorkerStartError> {
        let pool = match worker_exe {
            Some(exe) => TrtWorkerPool::start_with_exe(exe)?,
            None => TrtWorkerPool::start()?,
        };
        Ok(Arc::new(pool.with_upscale_resident_limit_source(
            upscale_resident_limit,
        )))
    }
}

trait TrtTaskSpawner: Send + Sync {
    fn spawn(&self, name: &str, task: Box<dyn FnOnce() + Send>) -> std::io::Result<()>;
}

struct DetachedTrtTaskSpawner;

impl TrtTaskSpawner for DetachedTrtTaskSpawner {
    fn spawn(&self, name: &str, task: Box<dyn FnOnce() + Send>) -> std::io::Result<()> {
        std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(task)
            .map(|_| ())
    }
}

#[derive(Default)]
struct TrtRetireGroupState {
    active: usize,
    closed: bool,
    #[cfg(test)]
    wait_started: Option<mpsc::Sender<usize>>,
}

struct TrtRetireGroup {
    state: Mutex<TrtRetireGroupState>,
    changed: Condvar,
}

impl TrtRetireGroup {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(TrtRetireGroupState::default()),
            changed: Condvar::new(),
        })
    }

    fn begin(self: &Arc<Self>) -> Option<TrtRetireActivity> {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if state.closed {
            return None;
        }
        state.active += 1;
        Some(TrtRetireActivity {
            group: Arc::clone(self),
        })
    }

    fn close(self: Arc<Self>, revision: TrtLifecycleRevision) -> TrtRetireBarrier {
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .closed = true;
        self.changed.notify_all();
        TrtRetireBarrier {
            revision,
            group: self,
        }
    }
}

struct TrtRetireActivity {
    group: Arc<TrtRetireGroup>,
}

impl Drop for TrtRetireActivity {
    fn drop(&mut self) {
        let mut state = self
            .group
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        debug_assert!(state.active > 0);
        state.active = state.active.saturating_sub(1);
        let completed = state.closed && state.active == 0;
        drop(state);
        if completed {
            self.group.changed.notify_all();
        }
    }
}

pub struct TrtRetireBarrier {
    revision: TrtLifecycleRevision,
    group: Arc<TrtRetireGroup>,
}

impl TrtRetireBarrier {
    pub fn wait(&self) {
        let mut state = self
            .group
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        while !state.closed || state.active != 0 {
            #[cfg(test)]
            if let Some(wait_started) = state.wait_started.take() {
                // Notify only after observing the actual barrier predicate, under
                // its mutex. The retire activity cannot complete before wait()
                // atomically releases that mutex.
                let _ = wait_started.send(state.active);
            }
            state = self
                .group
                .changed
                .wait(state)
                .unwrap_or_else(|error| error.into_inner());
        }
    }
}

pub struct TrtPackUninstallPermit {
    owner: Weak<TrtWorkerLifecycleOwner>,
    revision: TrtLifecycleRevision,
    retire_barrier: TrtRetireBarrier,
}

impl TrtPackUninstallPermit {
    pub fn wait_for_retirement(&self) {
        debug_assert_eq!(self.revision, self.retire_barrier.revision);
        self.retire_barrier.wait();
    }

    pub fn is_current(&self) -> bool {
        self.owner
            .upgrade()
            .is_some_and(|owner| owner.pack_uninstall_is_current(self.revision))
    }

    pub fn complete(self) {
        if let Some(owner) = self.owner.upgrade() {
            owner.complete_pack_uninstall(self.revision);
        }
    }
}

struct TrtRetireJob {
    pool: Arc<dyn TrtWorkerEndpoint>,
    activity: TrtRetireActivity,
}

struct TrtAttachedPool {
    endpoint: Mutex<Option<Arc<dyn TrtWorkerEndpoint>>>,
    activity: Mutex<Option<TrtRetireActivity>>,
    retire_tx: mpsc::Sender<TrtRetireJob>,
}

impl TrtAttachedPool {
    fn new(
        endpoint: Arc<dyn TrtWorkerEndpoint>,
        activity: TrtRetireActivity,
        retire_tx: mpsc::Sender<TrtRetireJob>,
    ) -> Arc<Self> {
        Arc::new(Self {
            endpoint: Mutex::new(Some(endpoint)),
            activity: Mutex::new(Some(activity)),
            retire_tx,
        })
    }

    fn with_endpoint<T>(&self, apply: impl FnOnce(&dyn TrtWorkerEndpoint) -> T) -> T {
        let endpoint = self
            .endpoint
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        apply(endpoint.as_deref().expect("attached TRT endpoint"))
    }
}

impl TrtWorkerEndpoint for TrtAttachedPool {
    fn load_model(&self, source: &TrtModelSource) -> Result<u64, String> {
        self.with_endpoint(|endpoint| endpoint.load_model(source))
    }

    fn infer(
        &self,
        source: &TrtModelSource,
        input: &Array4<f32>,
        output: &mut Vec<f32>,
        measure_timings: bool,
    ) -> TrtInferenceResult<String> {
        self.with_endpoint(|endpoint| endpoint.infer(source, input, output, measure_timings))
    }

    fn diagnostic_data_dir(&self) -> Result<PathBuf, String> {
        self.with_endpoint(|endpoint| endpoint.diagnostic_data_dir())
    }

    fn is_dead(&self) -> bool {
        self.with_endpoint(|endpoint| endpoint.is_dead())
    }
}

impl Drop for TrtAttachedPool {
    fn drop(&mut self) {
        let endpoint = self
            .endpoint
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        let activity = self
            .activity
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        if let (Some(pool), Some(activity)) = (endpoint, activity) {
            retain_or_send_retire_job(&self.retire_tx, TrtRetireJob { pool, activity });
        }
    }
}

enum TrtWorkerState {
    Disabled {
        revision: TrtLifecycleRevision,
        reason: TrtDisabledReason,
    },
    Eligible {
        revision: TrtLifecycleRevision,
        budget: TrtRecoveryBudget,
        resume_pool_id: Option<TrtWorkerPoolId>,
    },
    Starting {
        ticket: TrtStartTicket,
        budget: TrtRecoveryBudget,
        resume_pool_id: Option<TrtWorkerPoolId>,
    },
    Attached {
        revision: TrtLifecycleRevision,
        pool_id: TrtWorkerPoolId,
        pool: Arc<TrtAttachedPool>,
        budget: TrtRecoveryBudget,
    },
    Failed {
        revision: TrtLifecycleRevision,
        failure: TrtLifecycleFailure,
    },
}

impl TrtWorkerState {
    fn revision(&self) -> TrtLifecycleRevision {
        match self {
            Self::Disabled { revision, .. }
            | Self::Eligible { revision, .. }
            | Self::Attached { revision, .. }
            | Self::Failed { revision, .. } => *revision,
            Self::Starting { ticket, .. } => ticket.revision,
        }
    }

    fn phase(&self) -> TrtWorkerPhase {
        match self {
            Self::Disabled { .. } => TrtWorkerPhase::Disabled,
            Self::Eligible { .. } => TrtWorkerPhase::Eligible,
            Self::Starting { .. } => TrtWorkerPhase::Starting,
            Self::Attached { .. } => TrtWorkerPhase::Attached,
            Self::Failed { .. } => TrtWorkerPhase::Failed,
        }
    }
}

struct TrtWorkerInner {
    requested_backend: TrtRequestedBackend,
    state: TrtWorkerState,
    retire_group: Arc<TrtRetireGroup>,
    next_revision: u64,
    next_attempt_id: u64,
    next_pool_id: u64,
    notice: Option<WorkerNotice>,
}

impl TrtWorkerInner {
    fn advance_revision(&mut self) -> (TrtLifecycleRevision, Arc<TrtRetireGroup>) {
        self.next_revision = self.next_revision.wrapping_add(1).max(1);
        let revision = TrtLifecycleRevision(self.next_revision);
        let retired_group = std::mem::replace(&mut self.retire_group, TrtRetireGroup::new());
        (revision, retired_group)
    }

    fn allocate_ticket(
        &mut self,
        revision: TrtLifecycleRevision,
        cause: TrtStartCause,
    ) -> TrtStartTicket {
        self.next_attempt_id = self.next_attempt_id.wrapping_add(1).max(1);
        TrtStartTicket {
            revision,
            attempt_id: self.next_attempt_id,
            requested_backend: TrtRequestedBackend::TensorRt,
            cause,
        }
    }

    fn allocate_pool_id(&mut self) -> TrtWorkerPoolId {
        self.next_pool_id = self.next_pool_id.wrapping_add(1).max(1);
        TrtWorkerPoolId(self.next_pool_id)
    }
}

#[derive(Default)]
struct BuiltinEngineCache {
    epoch: u64,
    value: Option<Arc<BuiltinEngineSet>>,
    background_pending: bool,
}

pub struct TrtWorkerLifecycleOwner {
    // Lock order: inner -> builtin_engines or AI use tracker, never the reverse.
    // Never do I/O holding these locks.
    builtin_engines: Mutex<BuiltinEngineCache>,
    inner: Mutex<TrtWorkerInner>,
    changed: Condvar,
    factory: Arc<dyn TrtPoolFactory>,
    task_spawner: Arc<dyn TrtTaskSpawner>,
    retry_backoff: Duration,
    worker_exe: Option<PathBuf>,
    retire_tx: Mutex<Option<mpsc::Sender<TrtRetireJob>>>,
    upscale_resident_limit: Arc<AtomicU32>,
    ai_use_tracker: Arc<crate::ai::idle_release::AiUseTracker>,
}

impl TrtWorkerLifecycleOwner {
    pub(crate) fn ai_use_tracker(&self) -> Arc<crate::ai::idle_release::AiUseTracker> {
        Arc::clone(&self.ai_use_tracker)
    }

    /// Retire an unused pool without invalidating results produced by this generation.
    pub(crate) fn release_idle_worker(&self) -> bool {
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        let TrtWorkerState::Attached {
            revision,
            pool_id,
            pool,
            budget,
        } = &inner.state
        else {
            return false;
        };
        // Routes clone the pool only under inner. Recheck activity after acquiring it,
        // so an old release decision cannot retire a newly used worker.
        if Arc::strong_count(pool) != 1 || !self.ai_use_tracker.still_idle() {
            return false;
        }
        let next = TrtWorkerState::Eligible {
            revision: *revision,
            budget: *budget,
            resume_pool_id: Some(*pool_id),
        };
        let retired = Self::pool_from_state(std::mem::replace(&mut inner.state, next));
        self.retire_pool(retired);
        drop(inner);
        self.changed.notify_all();
        true
    }

    /// Read-only UI projection: this never touches the filesystem.
    pub fn builtin_engine_set(&self) -> Option<Arc<BuiltinEngineSet>> {
        self.builtin_engines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .value
            .clone()
    }

    fn replace_builtin_engine_set(&self, value: Option<Arc<BuiltinEngineSet>>) {
        let mut cache = self
            .builtin_engines
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        cache.epoch = cache.epoch.wrapping_add(1);
        cache.value = value;
    }

    /// Update completion preserves backend, revision, pool and existing leases.
    pub fn pack_updated(&self, engines: BuiltinEngineSet) {
        // Serialize replacement with a request's predicate read and Condvar wait.
        let inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        self.replace_builtin_engine_set(Some(Arc::new(engines)));
        drop(inner);
        self.changed.notify_all();
    }

    fn builtin_engine_epoch(&self) -> u64 {
        self.builtin_engines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .epoch
    }

    fn publish_builtin_engine_set(&self, epoch: u64, engines: BuiltinEngineSet) {
        let mut cache = self
            .builtin_engines
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if cache.epoch == epoch {
            cache.value = Some(Arc::new(engines));
        }
    }

    fn compute_builtin_engine_set(&self) {
        let epoch = self.builtin_engine_epoch();
        let engines = self.factory.builtin_engine_set();
        self.publish_builtin_engine_set(epoch, engines);
    }

    /// Request at most one background computation. No filesystem work on the caller.
    pub fn request_builtin_engine_set(self: &Arc<Self>) {
        let epoch = {
            let mut cache = self
                .builtin_engines
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if cache.value.is_some() || cache.background_pending {
                return;
            }
            cache.background_pending = true;
            cache.epoch
        };
        let owner = self.clone();
        if let Err(error) = self.task_spawner.spawn(
            "trt-engine-set",
            Box::new(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    owner.factory.builtin_engine_set()
                }));
                match result {
                    Ok(engines) => owner.publish_builtin_engine_set(epoch, engines),
                    Err(_) => {
                        crate::logger::log("[AI] TRT engine set computation panicked");
                        owner.publish_builtin_engine_set(epoch, BuiltinEngineSet::default());
                    }
                }
                owner
                    .builtin_engines
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .background_pending = false;
            }),
        ) {
            self.builtin_engines
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .background_pending = false;
            crate::logger::log(format!("[AI] TRT engine set task failed: {error}"));
            self.publish_builtin_engine_set(epoch, BuiltinEngineSet::default());
        }
    }

    pub(crate) fn upscale_resident_limit_source(&self) -> Arc<AtomicU32> {
        self.upscale_resident_limit.clone()
    }

    pub(crate) fn set_upscale_resident_limit(&self, limit: u32) {
        self.upscale_resident_limit
            .store(limit.clamp(1, 5), Ordering::Relaxed);
    }

    pub(crate) fn upscale_resident_limit(&self) -> u32 {
        self.upscale_resident_limit.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(crate) fn attached_for_route_test() -> Arc<Self> {
        tests::attached_owner()
    }

    #[cfg(test)]
    pub(crate) fn observed_upscale_for_test() -> (Arc<Self>, Arc<Mutex<Vec<TrtModelSource>>>) {
        tests::observed_upscale_owner()
    }

    pub fn new() -> Arc<Self> {
        Self::new_with_worker_exe(None)
    }

    pub fn new_for_diagnostic_worker(worker_exe: PathBuf) -> Arc<Self> {
        Self::new_with_worker_exe(Some(worker_exe))
    }

    fn new_with_worker_exe(worker_exe: Option<PathBuf>) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(TrtWorkerInner {
                requested_backend: TrtRequestedBackend::Local,
                state: TrtWorkerState::Disabled {
                    revision: TrtLifecycleRevision(0),
                    reason: TrtDisabledReason::BackendNotRequested,
                },
                retire_group: TrtRetireGroup::new(),
                next_revision: 0,
                next_attempt_id: 0,
                next_pool_id: 0,
                notice: None,
            }),
            builtin_engines: Mutex::new(BuiltinEngineCache::default()),
            changed: Condvar::new(),
            factory: Arc::new(RealTrtPoolFactory),
            task_spawner: Arc::new(DetachedTrtTaskSpawner),
            retry_backoff: START_RETRY_BACKOFF,
            worker_exe,
            retire_tx: Mutex::new(None),
            ai_use_tracker: Arc::new(crate::ai::idle_release::AiUseTracker::default()),
            upscale_resident_limit: Arc::new(AtomicU32::new(
                crate::settings::AI_UPSCALE_RESIDENT_LIMIT_DEFAULT,
            )),
        })
    }

    #[cfg(test)]
    fn new_for_test(
        factory: Arc<dyn TrtPoolFactory>,
        task_spawner: Arc<dyn TrtTaskSpawner>,
    ) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(TrtWorkerInner {
                requested_backend: TrtRequestedBackend::Local,
                state: TrtWorkerState::Disabled {
                    revision: TrtLifecycleRevision(0),
                    reason: TrtDisabledReason::BackendNotRequested,
                },
                retire_group: TrtRetireGroup::new(),
                next_revision: 0,
                next_attempt_id: 0,
                next_pool_id: 0,
                notice: None,
            }),
            builtin_engines: Mutex::new(BuiltinEngineCache::default()),
            changed: Condvar::new(),
            factory,
            task_spawner,
            retry_backoff: Duration::ZERO,
            worker_exe: None,
            retire_tx: Mutex::new(None),
            ai_use_tracker: Arc::new(crate::ai::idle_release::AiUseTracker::default()),
            upscale_resident_limit: Arc::new(AtomicU32::new(
                crate::settings::AI_UPSCALE_RESIDENT_LIMIT_DEFAULT,
            )),
        })
    }

    pub fn configure_at_app_start(&self, backend: AiBackend) {
        let requested = TrtRequestedBackend::from_backend(backend);
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        if inner.state.revision() != TrtLifecycleRevision(0) {
            return;
        }
        let (revision, retired_group) = inner.advance_revision();
        inner.requested_backend = requested;
        inner.notice = None;
        inner.state = if requested == TrtRequestedBackend::TensorRt {
            TrtWorkerState::Eligible {
                revision,
                budget: TrtRecoveryBudget::default(),
                resume_pool_id: None,
            }
        } else {
            TrtWorkerState::Disabled {
                revision,
                reason: TrtDisabledReason::BackendNotRequested,
            }
        };
        drop(inner);
        drop(retired_group.close(revision));
        self.changed.notify_all();
    }

    pub fn select_backend(self: &Arc<Self>, backend: AiBackend) {
        let requested = TrtRequestedBackend::from_backend(backend);
        let (ticket, retired, retired_group, revision) = {
            let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            if matches!(
                inner.state,
                TrtWorkerState::Disabled {
                    reason: TrtDisabledReason::AppRetired,
                    ..
                }
            ) {
                return;
            }
            if matches!(
                inner.state,
                TrtWorkerState::Disabled {
                    reason: TrtDisabledReason::PackUninstalling,
                    ..
                }
            ) {
                inner.requested_backend = requested;
                inner.notice = None;
                drop(inner);
                self.changed.notify_all();
                return;
            }
            let (revision, retired_group) = inner.advance_revision();
            inner.requested_backend = requested;
            inner.notice = None;
            let state = if requested == TrtRequestedBackend::TensorRt {
                self.replace_builtin_engine_set(None);
                let ticket = inner.allocate_ticket(revision, TrtStartCause::BackendEnabled);
                TrtWorkerState::Starting {
                    ticket,
                    budget: TrtRecoveryBudget::default(),
                    resume_pool_id: None,
                }
            } else {
                TrtWorkerState::Disabled {
                    revision,
                    reason: TrtDisabledReason::BackendNotRequested,
                }
            };
            let old = std::mem::replace(&mut inner.state, state);
            let retired = Self::pool_from_state(old);
            let ticket = match inner.state {
                TrtWorkerState::Starting { ticket, .. } => Some(ticket),
                _ => None,
            };
            (ticket, retired, retired_group, revision)
        };
        drop(retired_group.close(revision));
        self.changed.notify_all();
        self.retire_pool(retired);
        if let Some(ticket) = ticket {
            self.launch_attempt(ticket, Duration::ZERO);
        }
    }

    pub fn pack_installed(self: &Arc<Self>) {
        let (ticket, retired, retired_group, revision) = {
            let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            if matches!(
                inner.state,
                TrtWorkerState::Disabled {
                    reason: TrtDisabledReason::AppRetired,
                    ..
                }
            ) {
                return;
            }
            self.replace_builtin_engine_set(None);
            if matches!(
                inner.state,
                TrtWorkerState::Disabled {
                    reason: TrtDisabledReason::PackUninstalling,
                    ..
                }
            ) {
                inner.requested_backend = TrtRequestedBackend::TensorRt;
                inner.notice = None;
                drop(inner);
                self.changed.notify_all();
                return;
            }
            let (revision, retired_group) = inner.advance_revision();
            inner.requested_backend = TrtRequestedBackend::TensorRt;
            inner.notice = None;
            let ticket = inner.allocate_ticket(revision, TrtStartCause::PackInstalled);
            let old = std::mem::replace(
                &mut inner.state,
                TrtWorkerState::Starting {
                    ticket,
                    budget: TrtRecoveryBudget::default(),
                    resume_pool_id: None,
                },
            );
            (ticket, Self::pool_from_state(old), retired_group, revision)
        };
        drop(retired_group.close(revision));
        self.changed.notify_all();
        self.retire_pool(retired);
        self.launch_attempt(ticket, Duration::ZERO);
    }

    pub fn manual_restart(self: &Arc<Self>, expected_revision: TrtLifecycleRevision) -> bool {
        let ticket = {
            let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            if inner.requested_backend != TrtRequestedBackend::TensorRt
                || inner.state.revision() != expected_revision
                || !matches!(inner.state, TrtWorkerState::Failed { .. })
            {
                return false;
            }
            self.replace_builtin_engine_set(None);
            let (revision, retired_group) = inner.advance_revision();
            inner.notice = None;
            let ticket = inner.allocate_ticket(revision, TrtStartCause::ManualRestart);
            inner.state = TrtWorkerState::Starting {
                ticket,
                budget: TrtRecoveryBudget::default(),
                resume_pool_id: None,
            };
            (ticket, retired_group, revision)
        };
        let (ticket, retired_group, revision) = ticket;
        drop(retired_group.close(revision));
        self.changed.notify_all();
        self.launch_attempt(ticket, Duration::ZERO);
        true
    }

    pub fn retire(&self) {
        let (retired, retired_group, revision) = {
            let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            if matches!(
                inner.state,
                TrtWorkerState::Disabled {
                    reason: TrtDisabledReason::AppRetired,
                    ..
                }
            ) {
                return;
            }
            let (revision, retired_group) = inner.advance_revision();
            inner.requested_backend = TrtRequestedBackend::Local;
            inner.notice = None;
            let old = std::mem::replace(
                &mut inner.state,
                TrtWorkerState::Disabled {
                    revision,
                    reason: TrtDisabledReason::AppRetired,
                },
            );
            (Self::pool_from_state(old), retired_group, revision)
        };
        drop(retired_group.close(revision));
        self.changed.notify_all();
        self.retire_pool(retired);
    }

    pub fn begin_pack_uninstall(self: &Arc<Self>) -> Option<TrtPackUninstallPermit> {
        let (retired, retired_group, revision) = {
            let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            if matches!(
                inner.state,
                TrtWorkerState::Disabled {
                    reason: TrtDisabledReason::AppRetired,
                    ..
                }
            ) {
                return None;
            }
            if matches!(
                inner.state,
                TrtWorkerState::Disabled {
                    reason: TrtDisabledReason::PackUninstalling,
                    ..
                }
            ) {
                return None;
            }
            self.replace_builtin_engine_set(None);
            let (revision, retired_group) = inner.advance_revision();
            inner.requested_backend = TrtRequestedBackend::Local;
            inner.notice = None;
            let old = std::mem::replace(
                &mut inner.state,
                TrtWorkerState::Disabled {
                    revision,
                    reason: TrtDisabledReason::PackUninstalling,
                },
            );
            (Self::pool_from_state(old), retired_group, revision)
        };
        let retire_barrier = retired_group.close(revision);
        self.changed.notify_all();
        self.retire_pool(retired);
        Some(TrtPackUninstallPermit {
            owner: Arc::downgrade(self),
            revision,
            retire_barrier,
        })
    }

    fn pack_uninstall_is_current(&self, revision: TrtLifecycleRevision) -> bool {
        let inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        inner.state.revision() == revision
            && matches!(
                inner.state,
                TrtWorkerState::Disabled {
                    reason: TrtDisabledReason::PackUninstalling,
                    ..
                }
            )
    }

    fn complete_pack_uninstall(&self, expected_revision: TrtLifecycleRevision) {
        let (retired_group, revision) = {
            let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            if inner.state.revision() != expected_revision
                || !matches!(
                    inner.state,
                    TrtWorkerState::Disabled {
                        reason: TrtDisabledReason::PackUninstalling,
                        ..
                    }
                )
            {
                return;
            }
            self.replace_builtin_engine_set(None);
            let requested = inner.requested_backend;
            let (revision, retired_group) = inner.advance_revision();
            inner.state = if requested == TrtRequestedBackend::TensorRt {
                TrtWorkerState::Eligible {
                    revision,
                    budget: TrtRecoveryBudget::default(),
                    resume_pool_id: None,
                }
            } else {
                TrtWorkerState::Disabled {
                    revision,
                    reason: TrtDisabledReason::BackendNotRequested,
                }
            };
            (retired_group, revision)
        };
        drop(retired_group.close(revision));
        self.changed.notify_all();
    }

    pub fn snapshot(&self) -> TrtWorkerSnapshot {
        let inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        TrtWorkerSnapshot {
            revision: inner.state.revision(),
            phase: inner.state.phase(),
            pack_uninstalling: matches!(
                inner.state,
                TrtWorkerState::Disabled {
                    reason: TrtDisabledReason::PackUninstalling,
                    ..
                }
            ),
        }
    }

    pub fn take_notice(&self) -> Option<WorkerNotice> {
        self.inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .notice
            .take()
    }

    pub fn route_generation(
        &self,
        kind: ModelKind,
        source: Option<&TrtModelSource>,
    ) -> TrtRouteGeneration {
        let inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        if TrtModelSource::for_route(kind, source, self.builtin_engine_set().as_deref()).is_some() {
            let pool_id = match &inner.state {
                TrtWorkerState::Attached { pool_id, .. } => Some(*pool_id),
                TrtWorkerState::Eligible { resume_pool_id, .. }
                | TrtWorkerState::Starting { resume_pool_id, .. } => *resume_pool_id,
                _ => None,
            };
            if let Some(pool_id) = pool_id {
                return TrtRouteGeneration::Worker {
                    revision: inner.state.revision(),
                    pool_id,
                };
            }
        }
        TrtRouteGeneration::DirectMl {
            revision: inner.state.revision(),
        }
    }

    /// Resolve one model's route on an AI request thread, before GPU model preparation.
    /// Request cancellation never cancels the process-wide worker startup.
    pub fn request_route(
        self: &Arc<Self>,
        kind: ModelKind,
        source: Option<&TrtModelSource>,
        cancel: &AtomicBool,
    ) -> Result<TrtInferenceRoute, AiError> {
        let mut wait_started = None;
        let mut ai_use = None;
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        let (result, outcome, reason) = loop {
            // Cancellation wins over every lifecycle terminal, including a concurrently
            // attached pool or failed startup, just as it does for runtime initialization.
            if cancel.load(Ordering::Acquire) {
                break (
                    Err(AiError::Cancelled),
                    "cancelled",
                    crate::safe_format!("cancelled"),
                );
            }
            // Terminal states do not need pack metadata, even if the cache is empty.
            match &inner.state {
                TrtWorkerState::Disabled { reason, .. } => {
                    break (
                        Ok(TrtInferenceRoute::direct_ml_at_revision(
                            inner.state.revision(),
                        )),
                        "direct_ml",
                        match reason {
                            TrtDisabledReason::BackendNotRequested => {
                                crate::safe_format!("disabled: BackendNotRequested")
                            }
                            TrtDisabledReason::PackUninstalling => {
                                crate::safe_format!("disabled: PackUninstalling")
                            }
                            TrtDisabledReason::AppRetired => {
                                crate::safe_format!("disabled: AppRetired")
                            }
                            TrtDisabledReason::PackUnavailable(status) => match status {
                                PackStatus::Valid => {
                                    crate::safe_format!("disabled: PackUnavailable(Valid)")
                                }
                                PackStatus::Missing => {
                                    crate::safe_format!("disabled: PackUnavailable(Missing)")
                                }
                                PackStatus::Stale(version) => crate::safe_format!(
                                    "disabled: PackUnavailable(Stale({version}))"
                                ),
                                PackStatus::Corrupt(detail) => crate::safe_format!(
                                    "disabled: PackUnavailable(Corrupt({detail}))"
                                ),
                            },
                        },
                    );
                }
                TrtWorkerState::Failed { failure, .. } => {
                    break (
                        Ok(TrtInferenceRoute::direct_ml_at_revision(
                            inner.state.revision(),
                        )),
                        "direct_ml",
                        {
                            let kind = match failure {
                                TrtLifecycleFailure::Start(error) => match error.kind {
                                    WorkerStartFailureKind::ProcessSpawn => "ProcessSpawn",
                                    WorkerStartFailureKind::Transport => "Transport",
                                    WorkerStartFailureKind::Timeout => "Timeout",
                                    WorkerStartFailureKind::Protocol => "Protocol",
                                    WorkerStartFailureKind::ParentSetup => "ParentSetup",
                                    WorkerStartFailureKind::RuntimeInit => "RuntimeInit",
                                    WorkerStartFailureKind::CommandRejected => "CommandRejected",
                                },
                                TrtLifecycleFailure::DiedDuringInfer { .. } => "DiedDuringInfer",
                                TrtLifecycleFailure::Internal { .. } => "Internal",
                            };
                            crate::safe_format!(
                                "start failed: kind={kind} detail_chars={}",
                                failure.detail().chars().count()
                            )
                        },
                    );
                }
                _ => {}
            }
            let engines = if model_uses_trt_worker(kind) {
                match self.builtin_engine_set() {
                    Some(engines) => Some(engines),
                    None => {
                        drop(inner);
                        self.compute_builtin_engine_set();
                        inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
                        continue;
                    }
                }
            } else {
                None
            };
            let route_source = TrtModelSource::for_route(kind, source, engines.as_deref());
            if route_source.is_none() {
                break (
                    Ok(TrtInferenceRoute::direct_ml_at_revision(
                        inner.state.revision(),
                    )),
                    "direct_ml",
                    crate::safe_format!("model outside pack"),
                );
            }
            // Begin only for a worker route, before waiting for startup. Moving this
            // guard into the lease keeps the whole request covered without a gap.
            ai_use.get_or_insert_with(|| self.ai_use_tracker.begin());
            match &inner.state {
                TrtWorkerState::Attached {
                    revision,
                    pool_id,
                    pool,
                    ..
                } => {
                    break (
                        Ok(TrtInferenceRoute::worker(
                            *revision,
                            *pool_id,
                            Arc::clone(pool),
                            Arc::downgrade(self),
                            route_source.expect("eligible route owns a source"),
                            ai_use.take().expect("worker route owns AI activity"),
                        )),
                        "trt",
                        crate::safe_format!("attached"),
                    );
                }
                TrtWorkerState::Eligible {
                    revision,
                    budget,
                    resume_pool_id,
                } => {
                    let revision = *revision;
                    let budget = *budget;
                    let resume_pool_id = *resume_pool_id;
                    let ticket = inner.allocate_ticket(revision, TrtStartCause::LazyDemand);
                    inner.state = TrtWorkerState::Starting {
                        ticket,
                        budget,
                        resume_pool_id,
                    };
                    wait_started.get_or_insert_with(Instant::now);
                    drop(inner);
                    self.changed.notify_all();
                    self.launch_attempt(ticket, Duration::ZERO);
                    inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
                }
                TrtWorkerState::Starting { .. } => {
                    wait_started.get_or_insert_with(Instant::now);
                    // A waiter owns no retire activity and never waits for an uninstall
                    // barrier. Reconsider the current state after every wake, including
                    // revision changes and retries within the same revision.
                    inner = self
                        .changed
                        .wait_timeout(inner, Duration::from_millis(50))
                        .unwrap_or_else(|error| error.into_inner())
                        .0;
                }
                TrtWorkerState::Disabled { .. } | TrtWorkerState::Failed { .. } => {
                    unreachable!("terminal states are handled before model routing")
                }
            }
        };
        drop(inner);
        if let Some(started) = wait_started {
            let wait_ms = started.elapsed().as_secs_f64() * 1000.0;
            crate::log!("[AI] TRT route wait: {wait_ms:.1} ms -> {outcome} ({reason})");
            crate::perf_event!("ai", "trt_route_wait", {
                "wait_ms": wait_ms, "result": outcome, "reason": reason,
            });
        }
        result
    }

    /// Read the startup handshake before diagnostic callers load any GPU model.
    pub fn diagnostic_data_dir(&self) -> Result<PathBuf, String> {
        let pool = {
            let inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            match &inner.state {
                TrtWorkerState::Attached { pool, .. } => Arc::clone(pool),
                _ => return Err("TensorRT worker is not attached".to_owned()),
            }
        };
        pool.diagnostic_data_dir()
    }

    pub fn wait_for_diagnostic_start(&self, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        loop {
            match &inner.state {
                TrtWorkerState::Attached { .. } => return Ok(()),
                TrtWorkerState::Failed { failure, .. } => {
                    return Err(failure.detail().to_owned());
                }
                TrtWorkerState::Disabled { reason, .. } => {
                    return Err(format!("TensorRT worker disabled: {reason:?}"));
                }
                TrtWorkerState::Eligible { .. } | TrtWorkerState::Starting { .. } => {}
            }
            let now = Instant::now();
            if now >= deadline {
                return Err("TensorRT worker lifecycle wait timed out".to_owned());
            }
            let waited = self
                .changed
                .wait_timeout(inner, deadline.saturating_duration_since(now))
                .unwrap_or_else(|error| error.into_inner());
            inner = waited.0;
        }
    }

    fn launch_attempt(self: &Arc<Self>, ticket: TrtStartTicket, delay: Duration) {
        let Some(activity) = self.begin_ticket_activity(ticket) else {
            return;
        };
        let owner = Arc::clone(self);
        let ai_use = self.ai_use_tracker.begin();
        let task: Box<dyn FnOnce() + Send> = Box::new(move || {
            let _ai_use = ai_use;
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                owner.run_attempt(ticket, delay)
            }));
            match outcome {
                Ok(Some(outcome)) => owner.complete_attempt(ticket, outcome, activity),
                Ok(None) => {}
                Err(_) => owner.complete_attempt(
                    ticket,
                    TrtStartOutcome::Internal {
                        kind: TrtLifecycleInternalFailure::TaskPanicked,
                        detail: "TensorRT worker lifecycle task panicked".to_owned(),
                    },
                    activity,
                ),
            }
        });
        if let Err(error) = self.task_spawner.spawn("trt-worker-lifecycle", task) {
            // `task` and its activity were dropped by the failed spawn. Publish the typed failure
            // with a fresh activity so an uninstall barrier still covers the retry decision.
            let Some(activity) = self.begin_ticket_activity(ticket) else {
                return;
            };
            self.complete_attempt(
                ticket,
                TrtStartOutcome::StartFailed(WorkerStartError::new(
                    WorkerStartFailureKind::ProcessSpawn,
                    format!("TensorRT lifecycle task spawn failed: {error}"),
                )),
                activity,
            );
        }
    }

    fn begin_ticket_activity(&self, ticket: TrtStartTicket) -> Option<TrtRetireActivity> {
        let inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        if inner.requested_backend != ticket.requested_backend
            || !Self::state_has_ticket(&inner.state, ticket)
        {
            return None;
        }
        inner.retire_group.begin()
    }

    fn run_attempt(
        self: &Arc<Self>,
        ticket: TrtStartTicket,
        delay: Duration,
    ) -> Option<TrtStartOutcome> {
        if !delay.is_zero() && !self.wait_for_ticket(ticket, delay) {
            return None;
        }
        if !self.ticket_is_current(ticket) {
            return None;
        }
        crate::logger::log(format!(
            "[AI] TRT worker lifecycle start cause={:?} revision={} attempt={}",
            ticket.cause, ticket.revision.0, ticket.attempt_id
        ));
        self.compute_builtin_engine_set();
        match self.factory.pack_status() {
            PackStatus::Valid => {}
            unavailable => {
                return Some(TrtStartOutcome::PackUnavailable(unavailable));
            }
        }
        let outcome = match self.factory.start(
            self.worker_exe.as_deref(),
            self.upscale_resident_limit_source(),
        ) {
            Ok(pool) => match self.ensure_reaper() {
                Ok(()) => TrtStartOutcome::Started(pool),
                Err(detail) => {
                    drop(pool);
                    TrtStartOutcome::Internal {
                        kind: TrtLifecycleInternalFailure::ReaperUnavailable(detail.clone()),
                        detail,
                    }
                }
            },
            Err(error) => TrtStartOutcome::StartFailed(error),
        };
        Some(outcome)
    }

    fn wait_for_ticket(&self, ticket: TrtStartTicket, delay: Duration) -> bool {
        let deadline = Instant::now() + delay;
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        loop {
            if !Self::state_has_ticket(&inner.state, ticket)
                || inner.requested_backend != ticket.requested_backend
            {
                return false;
            }
            let now = Instant::now();
            if now >= deadline {
                return true;
            }
            let waited = self
                .changed
                .wait_timeout(inner, deadline.saturating_duration_since(now))
                .unwrap_or_else(|error| error.into_inner());
            inner = waited.0;
        }
    }

    fn ticket_is_current(&self, ticket: TrtStartTicket) -> bool {
        let inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        inner.requested_backend == ticket.requested_backend
            && Self::state_has_ticket(&inner.state, ticket)
    }

    fn state_has_ticket(state: &TrtWorkerState, ticket: TrtStartTicket) -> bool {
        matches!(state, TrtWorkerState::Starting { ticket: current, .. } if *current == ticket)
    }

    fn complete_attempt(
        self: &Arc<Self>,
        ticket: TrtStartTicket,
        outcome: TrtStartOutcome,
        activity: TrtRetireActivity,
    ) {
        let mut retry = None;
        let mut stale_pool = None;
        {
            let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            let (budget, resume_pool_id) = match &inner.state {
                TrtWorkerState::Starting {
                    ticket: current,
                    budget,
                    resume_pool_id,
                } if *current == ticket && inner.requested_backend == ticket.requested_backend => {
                    (*budget, *resume_pool_id)
                }
                _ => {
                    if let TrtStartOutcome::Started(pool) = outcome {
                        stale_pool = Some((pool, activity));
                    }
                    drop(inner);
                    self.retire_endpoint(stale_pool);
                    return;
                }
            };

            match outcome {
                TrtStartOutcome::Started(pool) => {
                    let retire_tx = match self.reaper_sender() {
                        Ok(sender) => sender,
                        Err(detail) => {
                            drop(pool);
                            let failure = TrtLifecycleFailure::Internal {
                                kind: TrtLifecycleInternalFailure::ReaperUnavailable(
                                    detail.clone(),
                                ),
                                detail,
                            };
                            Self::publish_failed(&mut inner, ticket.revision, failure);
                            drop(inner);
                            self.changed.notify_all();
                            return;
                        }
                    };
                    let pool_id = resume_pool_id.unwrap_or_else(|| inner.allocate_pool_id());
                    let mut budget = budget;
                    budget.start_retries_used = 0;
                    inner.state = TrtWorkerState::Attached {
                        revision: ticket.revision,
                        pool_id,
                        pool: TrtAttachedPool::new(pool, activity, retire_tx),
                        budget,
                    };
                    crate::logger::log(format!(
                        "[AI] TRT worker attached revision={} pool={}",
                        ticket.revision.0, pool_id.0
                    ));
                }
                TrtStartOutcome::PackUnavailable(status) => {
                    inner.state = TrtWorkerState::Disabled {
                        revision: ticket.revision,
                        reason: TrtDisabledReason::PackUnavailable(status.clone()),
                    };
                    crate::logger::log(format!(
                        "[AI] TensorRT pack unavailable ({status:?}); DirectML で動作"
                    ));
                }
                TrtStartOutcome::StartFailed(error)
                    if error.kind.is_automatic_retry_allowed()
                        && budget.start_retries_used < MAX_START_RETRIES =>
                {
                    let mut budget = budget;
                    budget.start_retries_used += 1;
                    let next = inner
                        .allocate_ticket(ticket.revision, TrtStartCause::StartupTransientRetry);
                    inner.state = TrtWorkerState::Starting {
                        ticket: next,
                        budget,
                        resume_pool_id,
                    };
                    crate::logger::log(format!(
                        "[AI] TRT worker transient start failure; retry #{} / {}: {}",
                        budget.start_retries_used, MAX_START_RETRIES, error.detail
                    ));
                    retry = Some(next);
                }
                TrtStartOutcome::StartFailed(error) => {
                    crate::logger::log(format!(
                        "[AI] TRT worker spawn failed ({:?}): {}",
                        error.kind, error.detail
                    ));
                    let failure = TrtLifecycleFailure::Start(error);
                    Self::publish_failed(&mut inner, ticket.revision, failure);
                }
                TrtStartOutcome::Internal { kind, detail } => {
                    crate::logger::log(format!(
                        "[AI] TRT worker lifecycle internal failure ({kind:?}): {detail}"
                    ));
                    let failure = TrtLifecycleFailure::Internal { kind, detail };
                    Self::publish_failed(&mut inner, ticket.revision, failure);
                }
            }
        }
        self.changed.notify_all();
        if let Some(ticket) = retry {
            self.launch_attempt(ticket, self.retry_backoff);
        }
    }

    fn publish_failed(
        inner: &mut TrtWorkerInner,
        revision: TrtLifecycleRevision,
        failure: TrtLifecycleFailure,
    ) {
        let kind = match &failure {
            TrtLifecycleFailure::Start(error) => WorkerNoticeKind::SpawnFailed(error.kind),
            TrtLifecycleFailure::DiedDuringInfer { .. } => WorkerNoticeKind::DiedDuringInfer,
            TrtLifecycleFailure::Internal { .. } => WorkerNoticeKind::LifecycleFailed,
        };
        inner.notice = Some(WorkerNotice {
            revision,
            kind,
            detail: failure.detail().to_owned(),
        });
        inner.state = TrtWorkerState::Failed { revision, failure };
    }

    fn report_infer_success(&self, pool_id: TrtWorkerPoolId) {
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        if let TrtWorkerState::Attached {
            pool_id: current,
            budget,
            ..
        } = &mut inner.state
            && *current == pool_id
        {
            budget.infer_death_recoveries_used = 0;
        }
    }

    fn report_worker_died(self: &Arc<Self>, pool_id: TrtWorkerPoolId, detail: String) {
        let mut launch = None;
        let mut retired = None;
        {
            let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            let placeholder_revision = inner.state.revision();
            let old = std::mem::replace(
                &mut inner.state,
                TrtWorkerState::Disabled {
                    revision: placeholder_revision,
                    reason: TrtDisabledReason::BackendNotRequested,
                },
            );
            match old {
                TrtWorkerState::Attached {
                    revision,
                    pool_id: current,
                    pool,
                    mut budget,
                } if current == pool_id
                    && inner.requested_backend == TrtRequestedBackend::TensorRt =>
                {
                    retired = Some(pool);
                    if budget.infer_death_recoveries_used < MAX_INFER_DEATH_RECOVERIES {
                        budget.infer_death_recoveries_used += 1;
                        budget.start_retries_used = 0;
                        let ticket =
                            inner.allocate_ticket(revision, TrtStartCause::InferDeathRetry);
                        inner.state = TrtWorkerState::Starting {
                            ticket,
                            budget,
                            resume_pool_id: None,
                        };
                        crate::logger::log(format!(
                            "[AI] TRT worker death pool={} recovery #{} / {}: {}",
                            pool_id.0,
                            budget.infer_death_recoveries_used,
                            MAX_INFER_DEATH_RECOVERIES,
                            detail
                        ));
                        launch = Some(ticket);
                    } else {
                        let failure = TrtLifecycleFailure::DiedDuringInfer { pool_id, detail };
                        Self::publish_failed(&mut inner, revision, failure);
                    }
                }
                state => {
                    inner.state = state;
                    crate::logger::log(format!(
                        "[AI] stale TRT worker death ignored pool={}",
                        pool_id.0
                    ));
                }
            }
        }
        self.changed.notify_all();
        self.retire_pool(retired);
        if let Some(ticket) = launch {
            self.launch_attempt(ticket, Duration::ZERO);
        }
    }

    fn ensure_reaper(&self) -> Result<(), String> {
        let mut slot = self
            .retire_tx
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if slot.is_some() {
            return Ok(());
        }
        let (tx, rx) = mpsc::channel::<TrtRetireJob>();
        std::thread::Builder::new()
            .name("trt-worker-reaper".to_owned())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    drop(job.pool);
                    drop(job.activity);
                }
            })
            .map_err(|error| format!("TensorRT worker reaper spawn failed: {error}"))?;
        *slot = Some(tx);
        Ok(())
    }

    fn reaper_sender(&self) -> Result<mpsc::Sender<TrtRetireJob>, String> {
        self.retire_tx
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
            .ok_or_else(|| "TensorRT worker reaper sender missing".to_owned())
    }

    fn retire_pool(&self, pool: Option<Arc<TrtAttachedPool>>) {
        drop(pool);
    }

    fn retire_endpoint(&self, retired: Option<(Arc<dyn TrtWorkerEndpoint>, TrtRetireActivity)>) {
        let Some((pool, activity)) = retired else {
            return;
        };
        let sender = self
            .retire_tx
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        if let Some(sender) = sender {
            match sender.send(TrtRetireJob { pool, activity }) {
                Ok(()) => return,
                Err(error) => {
                    retain_stranded_retire_job(error.0);
                    return;
                }
            }
        }
        retain_stranded_retire_job(TrtRetireJob { pool, activity });
    }

    fn pool_from_state(state: TrtWorkerState) -> Option<Arc<TrtAttachedPool>> {
        match state {
            TrtWorkerState::Attached { pool, .. } => Some(pool),
            _ => None,
        }
    }
}

fn retain_or_send_retire_job(sender: &mpsc::Sender<TrtRetireJob>, job: TrtRetireJob) {
    if let Err(error) = sender.send(job) {
        retain_stranded_retire_job(error.0);
    }
}

fn retain_stranded_retire_job(job: TrtRetireJob) {
    // An attached pool can only exist after the reaper was created. If its receiver dies,
    // process-lifetime retention is safer than running a blocking Child::drop on a UI/request
    // caller. The retirement barrier intentionally remains closed in this internal-failure case.
    crate::logger::log("[AI] TRT worker reaper unavailable; retaining orphan until exit");
    static STRANDED_JOBS: OnceLock<Mutex<Vec<TrtRetireJob>>> = OnceLock::new();
    STRANDED_JOBS
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .push(job);
}

enum TrtStartOutcome {
    Started(Arc<dyn TrtWorkerEndpoint>),
    PackUnavailable(PackStatus),
    StartFailed(WorkerStartError),
    Internal {
        kind: TrtLifecycleInternalFailure,
        detail: String,
    },
}

pub struct TrtInferenceRoute {
    generation: TrtRouteGeneration,
    worker: Option<TrtWorkerLease>,
}

struct TrtWorkerLease {
    revision: TrtLifecycleRevision,
    pool_id: TrtWorkerPoolId,
    pool: Arc<TrtAttachedPool>,
    owner: Weak<TrtWorkerLifecycleOwner>,
    source: TrtModelSource,
    _ai_use: crate::ai::idle_release::AiUse,
}

impl TrtInferenceRoute {
    /// Local-only callers and fixtures have no lifecycle revision. Production request routing
    /// captures its current revision with `direct_ml_at_revision` under the lifecycle lock.
    pub(crate) fn direct_ml() -> Self {
        Self::direct_ml_at_revision(TrtLifecycleRevision(0))
    }

    fn direct_ml_at_revision(revision: TrtLifecycleRevision) -> Self {
        Self {
            generation: TrtRouteGeneration::DirectMl { revision },
            worker: None,
        }
    }

    fn worker(
        revision: TrtLifecycleRevision,
        pool_id: TrtWorkerPoolId,
        pool: Arc<TrtAttachedPool>,
        owner: Weak<TrtWorkerLifecycleOwner>,
        source: TrtModelSource,
        ai_use: crate::ai::idle_release::AiUse,
    ) -> Self {
        Self {
            generation: TrtRouteGeneration::Worker { revision, pool_id },
            worker: Some(TrtWorkerLease {
                revision,
                pool_id,
                pool,
                owner,
                source,
                _ai_use: ai_use,
            }),
        }
    }

    pub fn uses_worker(&self) -> bool {
        self.worker.is_some()
    }

    /// Immutable provenance acquired with the request route, independent of later lifecycle
    /// changes or T51 fallback. Mixed worker/DirectML results keep their original worker identity.
    pub fn generation(&self) -> TrtRouteGeneration {
        self.generation
    }

    pub fn effective_backend(&self) -> AiBackend {
        if self.uses_worker() {
            AiBackend::TensorRt
        } else {
            AiBackend::DirectMl
        }
    }

    pub fn fall_back_to_direct_ml(&mut self) {
        self.worker = None;
    }

    /// Write the worker tensor into a request-owned buffer, preserving its capacity for reuse.
    /// Only a successful result makes the contents of `output` an inference result.
    pub fn infer(
        &self,
        kind: ModelKind,
        input: &Array4<f32>,
        output: &mut Vec<f32>,
        measure_timings: bool,
    ) -> TrtInferenceResult<AiError> {
        let lease = self.worker.as_ref().ok_or_else(|| {
            (
                AiError::Ort("TensorRT inference was requested for a DirectML route".to_owned()),
                TrtInferenceTimings::default(),
            )
        })?;
        if kind != lease.source.kind() {
            return Err((
                AiError::Ort("TRT route model/source mismatch".to_owned()),
                TrtInferenceTimings::default(),
            ));
        }
        let model_load_start = measure_timings.then(Instant::now);
        let model_load_result = lease.pool.load_model(&lease.source);
        let model_load_ms =
            model_load_start.map_or(0.0, |start| start.elapsed().as_secs_f64() * 1000.0);
        if let Err(error) = model_load_result {
            lease.report_failure(format!("load_model({kind:?}): {error}"));
            return Err((
                AiError::Ort(format!("worker.load_model({kind:?}): {error}")),
                TrtInferenceTimings {
                    model_load_ms,
                    ..Default::default()
                },
            ));
        }
        match lease
            .pool
            .infer(&lease.source, input, output, measure_timings)
        {
            Ok((shape, mut timings)) => {
                timings.model_load_ms += model_load_ms;
                if let Some(owner) = lease.owner.upgrade() {
                    owner.report_infer_success(lease.pool_id);
                }
                Ok((shape, timings))
            }
            Err((error, mut timings)) => {
                timings.model_load_ms += model_load_ms;
                lease.report_failure(format!("infer({kind:?}): {error}"));
                Err((
                    AiError::Ort(format!("worker.infer({kind:?}): {error}")),
                    timings,
                ))
            }
        }
    }

    #[cfg(test)]
    fn pool_id(&self) -> Option<TrtWorkerPoolId> {
        self.worker.as_ref().map(|worker| worker.pool_id)
    }
}

impl TrtWorkerLease {
    fn report_failure(&self, detail: String) {
        if matches!(self.source, TrtModelSource::MangaJaNai { .. }) {
            crate::logger::log(format!("[AI] MangaJaNai TensorRT fallback: {detail}"));
            if let Some(owner) = self.owner.upgrade() {
                let mut inner = owner
                    .inner
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                if matches!(&inner.state, TrtWorkerState::Attached { pool_id, .. } if *pool_id == self.pool_id)
                {
                    inner.notice = Some(WorkerNotice {
                        revision: self.revision,
                        kind: WorkerNoticeKind::MangaJaNaiFallback,
                        detail: detail.clone(),
                    });
                }
            }
        }
        if !self.pool.is_dead() {
            return;
        }
        if let Some(owner) = self.owner.upgrade() {
            crate::logger::log(format!(
                "[AI] TRT worker died during infer revision={} pool={}: {}",
                self.revision.0, self.pool_id.0, detail
            ));
            owner.report_worker_died(self.pool_id, detail);
        }
    }
}

/// Builtin worker capabilities. Routing also requires the cached pack/file predicate.
pub const TRT_WORKER_MODEL_KINDS: [ModelKind; 7] = super::model_catalog::TRT_WORKER_MODELS;

pub fn model_uses_trt_worker(kind: ModelKind) -> bool {
    super::model_catalog::builtin(kind).is_some_and(|entry| entry.trt_worker)
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    type PipelineObserver = dyn Fn(ModelKind, &Array4<f32>, &mut Vec<f32>, &mut Vec<i64>) -> Result<(), String>
        + Send
        + Sync;

    pub(crate) struct FakePipeline {
        pub(crate) owner: Arc<TrtWorkerLifecycleOwner>,
        pub(crate) fail: Arc<AtomicBool>,
        pub(crate) infer_calls: Arc<AtomicUsize>,
        pub(crate) starts: Arc<AtomicUsize>,
    }

    pub(crate) struct ControlledPipeline {
        pub(crate) owner: Arc<TrtWorkerLifecycleOwner>,
        pub(crate) infer_calls: Arc<AtomicUsize>,
        pub(crate) starts: Arc<AtomicUsize>,
        spawner: Arc<super::tests::QueuedSpawner>,
    }

    impl ControlledPipeline {
        pub(crate) fn run_start(&self) {
            self.spawner.run_next();
        }

        pub(crate) fn wait_for_start(&self) {
            self.spawner.wait_for_pending(1);
        }

        pub(crate) fn report_worker_death(&self) {
            let pool_id = {
                let inner = self.owner.inner.lock().unwrap();
                match &inner.state {
                    TrtWorkerState::Attached { pool_id, .. } => *pool_id,
                    _ => panic!("controlled pipeline requires an attached worker"),
                }
            };
            self.owner
                .report_worker_died(pool_id, "controlled pipeline worker died".to_owned());
        }
    }

    struct PipelineEndpoint {
        fail: Arc<AtomicBool>,
        dead: AtomicBool,
        infer_calls: Arc<AtomicUsize>,
        observer: Option<Arc<PipelineObserver>>,
    }

    impl TrtWorkerEndpoint for PipelineEndpoint {
        fn load_model(&self, _source: &TrtModelSource) -> Result<u64, String> {
            Ok(0)
        }

        fn infer(
            &self,
            source: &TrtModelSource,
            input: &Array4<f32>,
            output: &mut Vec<f32>,
            _measure_timings: bool,
        ) -> TrtInferenceResult<String> {
            let kind = source.kind();
            self.infer_calls.fetch_add(1, Ordering::AcqRel);
            let timings = TrtInferenceTimings::default();
            if self.fail.load(Ordering::Acquire) {
                self.dead.store(true, Ordering::Release);
                return Err(("fake pipeline worker died".to_owned(), timings));
            }
            let scale = kind.pipeline_scale().expect("pipeline model") as usize;
            let (batch, channels, height, width) = input.dim();
            output.clear();
            output.reserve(batch * channels * height * width * scale * scale);
            for n in 0..batch {
                for c in 0..channels {
                    for y in 0..height * scale {
                        for x in 0..width * scale {
                            output.push(input[[n, c, y / scale, x / scale]]);
                        }
                    }
                }
            }
            let mut shape = vec![
                batch as i64,
                channels as i64,
                (height * scale) as i64,
                (width * scale) as i64,
            ];
            if let Some(observer) = &self.observer {
                observer(kind, input, output, &mut shape).map_err(|error| (error, timings))?;
            }
            Ok((shape, timings))
        }

        fn diagnostic_data_dir(&self) -> Result<PathBuf, String> {
            Ok(PathBuf::from("fake-pipeline-worker-data"))
        }

        fn is_dead(&self) -> bool {
            self.dead.load(Ordering::Acquire)
        }
    }

    struct PipelineFactory {
        fail: Arc<AtomicBool>,
        infer_calls: Arc<AtomicUsize>,
        starts: Arc<AtomicUsize>,
        observer: Option<Arc<PipelineObserver>>,
    }

    impl TrtPoolFactory for PipelineFactory {
        fn builtin_engine_set(&self) -> BuiltinEngineSet {
            BuiltinEngineSet::for_test(None)
        }

        fn pack_status(&self) -> PackStatus {
            PackStatus::Valid
        }

        fn start(
            &self,
            _worker_exe: Option<&Path>,
            _upscale_resident_limit: Arc<AtomicU32>,
        ) -> Result<Arc<dyn TrtWorkerEndpoint>, WorkerStartError> {
            self.starts.fetch_add(1, Ordering::AcqRel);
            Ok(Arc::new(PipelineEndpoint {
                fail: self.fail.clone(),
                dead: AtomicBool::new(false),
                infer_calls: self.infer_calls.clone(),
                observer: self.observer.clone(),
            }))
        }
    }

    pub(crate) fn fake_pipeline() -> FakePipeline {
        pipeline_with_spawner(super::tests::InlineSpawner::success())
    }

    /// Identity inference with request-local input observation/output injection.
    /// Observer errors model inference failures without killing the fake worker.
    pub(crate) fn observed_pipeline(
        observer: impl Fn(ModelKind, &Array4<f32>, &mut Vec<f32>, &mut Vec<i64>) -> Result<(), String>
        + Send
        + Sync
        + 'static,
    ) -> FakePipeline {
        pipeline_with_observer(
            super::tests::InlineSpawner::success(),
            Some(Arc::new(observer)),
        )
    }

    pub(crate) fn controlled_pipeline() -> ControlledPipeline {
        let spawner = super::tests::QueuedSpawner::new();
        let FakePipeline {
            owner,
            fail: _,
            infer_calls,
            starts,
        } = pipeline_with_spawner(spawner.clone());
        ControlledPipeline {
            owner,
            infer_calls,
            starts,
            spawner,
        }
    }

    fn pipeline_with_spawner(spawner: Arc<dyn TrtTaskSpawner>) -> FakePipeline {
        pipeline_with_observer(spawner, None)
    }

    fn pipeline_with_observer(
        spawner: Arc<dyn TrtTaskSpawner>,
        observer: Option<Arc<PipelineObserver>>,
    ) -> FakePipeline {
        let fail = Arc::new(AtomicBool::new(false));
        let infer_calls = Arc::new(AtomicUsize::new(0));
        let starts = Arc::new(AtomicUsize::new(0));
        let factory = Arc::new(PipelineFactory {
            fail: fail.clone(),
            infer_calls: infer_calls.clone(),
            starts: starts.clone(),
            observer,
        });
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, spawner);
        owner.configure_at_app_start(AiBackend::TensorRt);
        FakePipeline {
            owner,
            fail,
            infer_calls,
            starts,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;

    pub(super) fn attached_owner() -> Arc<TrtWorkerLifecycleOwner> {
        let factory = FakeFactory::new([FactoryOutcome::Success(FakeEndpoint::healthy())]);
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);
        route(&owner, anime_kind());
        owner
    }

    pub(super) fn observed_upscale_owner() -> (
        Arc<TrtWorkerLifecycleOwner>,
        Arc<Mutex<Vec<TrtModelSource>>>,
    ) {
        let mut endpoint = FakeEndpoint::healthy();
        Arc::get_mut(&mut endpoint).unwrap().output = FakeOutput::Upscale;
        let sources = endpoint.sources.clone();
        let factory = FakeFactory::new([FactoryOutcome::Success(endpoint)]);
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);
        route(&owner, anime_kind());
        (owner, sources)
    }

    fn manga_source(kind: ModelKind, folder: &str) -> TrtModelSource {
        let entry = crate::mangajanai_addon::MODELS
            .iter()
            .find(|entry| entry.kind == kind)
            .unwrap();
        TrtModelSource::MangaJaNai {
            kind,
            onnx_path: PathBuf::from(folder).join(entry.filename),
            engine_dir: PathBuf::from(folder).join("engines"),
        }
    }

    #[test]
    fn worker_948_manga_all_fourteen_lifecycle_routes_and_generation_matrix() {
        for entry in crate::mangajanai_addon::MODELS {
            let kind = entry.kind;
            let source = manga_source(kind, "admitted");
            let other_kind = crate::mangajanai_addon::MODELS
                .iter()
                .find(|entry| entry.kind != kind)
                .unwrap()
                .kind;
            let mismatched = manga_source(other_kind, "other");
            let factory = FakeFactory::new([FactoryOutcome::Success(FakeEndpoint::healthy())]);
            let spawner = QueuedSpawner::new();
            let owner = TrtWorkerLifecycleOwner::new_for_test(factory.clone(), spawner.clone());
            // Disabled: even a matching source cannot start a worker.
            assert!(!route_source(&owner, kind, Some(&source)).uses_worker());
            assert!(matches!(
                owner.route_generation(kind, Some(&source)),
                TrtRouteGeneration::DirectMl { .. }
            ));
            owner.configure_at_app_start(AiBackend::TensorRt);
            // Eligible: absent/mismatched source preserves lazy eligibility without starting.
            assert!(!route_source(&owner, kind, None).uses_worker());
            assert!(!route_source(&owner, kind, Some(&mismatched)).uses_worker());
            assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Eligible);
            assert!(matches!(
                owner.route_generation(kind, Some(&source)),
                TrtRouteGeneration::DirectMl { .. }
            ));
            assert_eq!(spawner.pending(), 0);
            let (_, first_request) = spawn_source_request(&owner, kind, Some(source.clone()));
            spawner.wait_for_pending(1);
            assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Starting);
            assert_request_waiting(&first_request);
            let (_, second_request) = spawn_source_request(&owner, kind, Some(source.clone()));
            assert_request_waiting(&second_request);
            assert!(matches!(
                owner.route_generation(kind, Some(&source)),
                TrtRouteGeneration::DirectMl { .. }
            ));
            spawner.run_next();
            assert!(receive_route(&first_request).uses_worker());
            assert!(receive_route(&second_request).uses_worker());
            assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Attached);
            assert!(route_source(&owner, kind, Some(&source)).uses_worker());
            assert!(!route_source(&owner, kind, None).uses_worker());
            assert!(!route_source(&owner, kind, Some(&mismatched)).uses_worker());
            assert!(matches!(
                owner.route_generation(kind, Some(&source)),
                TrtRouteGeneration::Worker { .. }
            ));
            assert!(matches!(
                owner.route_generation(kind, None),
                TrtRouteGeneration::DirectMl { .. }
            ));
            assert!(matches!(
                owner.route_generation(kind, Some(&mismatched)),
                TrtRouteGeneration::DirectMl { .. }
            ));
            assert_eq!(factory.starts.load(Ordering::Acquire), 1);

            let failed_factory =
                FakeFactory::new([FactoryOutcome::Failure(WorkerStartFailureKind::RuntimeInit)]);
            let failed = TrtWorkerLifecycleOwner::new_for_test(
                failed_factory.clone(),
                InlineSpawner::success(),
            );
            failed.configure_at_app_start(AiBackend::TensorRt);
            assert!(!route_source(&failed, kind, Some(&source)).uses_worker());
            assert_eq!(failed.snapshot().phase, TrtWorkerPhase::Failed);
            assert!(!route_source(&failed, kind, Some(&source)).uses_worker());
            assert!(matches!(
                failed.route_generation(kind, Some(&source)),
                TrtRouteGeneration::DirectMl { .. }
            ));
            assert_eq!(failed_factory.starts.load(Ordering::Acquire), 1);
        }
    }

    #[test]
    fn worker_948_manga_lease_keeps_request_source_and_failure_only_publishes_notice() {
        let endpoint = FakeEndpoint::healthy();
        let factory = FakeFactory::new([FactoryOutcome::Success(endpoint.clone())]);
        let owner =
            TrtWorkerLifecycleOwner::new_for_test(factory.clone(), InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);
        let kind = crate::mangajanai_addon::MODELS[0].kind;
        let old_source = manga_source(kind, "old-admitted");
        route_source(&owner, kind, Some(&old_source));
        let old_route = route_source(&owner, kind, Some(&old_source));
        let new_source = manga_source(kind, "new-admitted");
        let new_route = route_source(&owner, kind, Some(&new_source));
        let input = Array4::<f32>::zeros((1, 3, 2, 2));
        let mut output = Vec::new();
        old_route.infer(kind, &input, &mut output, false).unwrap();
        new_route.infer(kind, &input, &mut output, false).unwrap();
        old_route.infer(kind, &input, &mut output, false).unwrap();
        assert_eq!(
            *endpoint.sources.lock().unwrap(),
            vec![old_source.clone(), new_source, old_source]
        );
        endpoint.load_error.store(true, Ordering::Release);
        let before = owner.snapshot();
        assert!(old_route.infer(kind, &input, &mut output, false).is_err());
        assert_eq!(owner.snapshot(), before);
        assert_eq!(
            owner.take_notice().unwrap().kind,
            WorkerNoticeKind::MangaJaNaiFallback
        );
        assert!(owner.take_notice().is_none());
        endpoint.load_error.store(false, Ordering::Release);
        endpoint.fail.store(true, Ordering::Release);
        assert!(old_route.infer(kind, &input, &mut output, false).is_err());
        assert_eq!(
            owner.take_notice().unwrap().kind,
            WorkerNoticeKind::MangaJaNaiFallback
        );
        assert_eq!(owner.snapshot(), before);
        endpoint.fail.store(false, Ordering::Release);
        old_route.infer(kind, &input, &mut output, false).unwrap();
        assert_eq!(factory.starts.load(Ordering::Acquire), 1);
        assert_eq!(owner.snapshot(), before);
    }

    #[test]
    fn upscale_926_route_preserves_output_and_failed_inference_timings() {
        let endpoint = FakeEndpoint::healthy();
        let factory = FakeFactory::new([FactoryOutcome::Success(endpoint.clone())]);
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);
        route(&owner, anime_kind());
        let route = route(&owner, anime_kind());
        let input = Array4::<f32>::zeros((1, 3, 1, 1));
        let mut plain_output = vec![9.0; 12];
        let mut timed_output = vec![7.0; 12];
        let original_pointer = timed_output.as_ptr();
        let original_capacity = timed_output.capacity();
        let (plain_shape, plain_timings) = route
            .infer(anime_kind(), &input, &mut plain_output, false)
            .unwrap();
        let (timed_shape, timed_timings) = route
            .infer(anime_kind(), &input, &mut timed_output, true)
            .unwrap();
        assert_eq!(timed_output.as_ptr(), original_pointer);
        assert_eq!(timed_output.capacity(), original_capacity);
        assert_eq!(timed_output, vec![0.0; 3]);
        assert_eq!(plain_shape, timed_shape);
        assert_eq!(plain_output, timed_output);
        assert_eq!(plain_timings.ipc_roundtrip_ms, 0.0);
        assert_eq!(plain_timings.model_load_ms, 0.0);
        assert_eq!(timed_timings.ipc_roundtrip_ms, 7.0);
        assert_eq!(timed_timings.shm_write_ms, 1.0);
        assert_eq!(timed_timings.shm_read_ms, 2.0);
        assert_eq!(timed_timings.worker.unwrap().session_run_ms, 3.0);

        timed_output.fill(6.0);
        let (reused_shape, _) = route
            .infer(anime_kind(), &input, &mut timed_output, true)
            .unwrap();
        assert_eq!(reused_shape, timed_shape);
        assert_eq!(timed_output, plain_output);
        assert_eq!(timed_output.as_ptr(), original_pointer);
        assert_eq!(timed_output.capacity(), original_capacity);

        // A command-level inference failure retains IPC time without retiring a live endpoint.
        endpoint.fail.store(true, Ordering::Release);
        let (error, timings) = route
            .infer(anime_kind(), &input, &mut timed_output, true)
            .unwrap_err();
        assert_eq!(timed_output, plain_output);
        assert_eq!(timed_output.as_ptr(), original_pointer);
        assert!(error.to_string().contains("fake infer failure"));
        assert_eq!(timings.ipc_roundtrip_ms, 7.0);
        assert_eq!(timings.worker.unwrap().session_run_ms, 3.0);
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Attached);
    }

    #[test]
    fn upscale_926_diagnostic_path_is_read_from_the_attached_endpoint() {
        let factory = FakeFactory::new([FactoryOutcome::Success(FakeEndpoint::healthy())]);
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, InlineSpawner::success());
        assert!(owner.diagnostic_data_dir().is_err());
        owner.configure_at_app_start(AiBackend::TensorRt);
        route(&owner, anime_kind());
        assert_eq!(
            owner.diagnostic_data_dir().unwrap(),
            PathBuf::from("fake-worker-data")
        );
    }

    #[test]
    fn upscale_926_model_load_failure_returns_only_the_preparation_interval() {
        let endpoint = FakeEndpoint::healthy();
        let factory = FakeFactory::new([FactoryOutcome::Success(endpoint.clone())]);
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);
        route(&owner, anime_kind());
        let route = route(&owner, anime_kind());
        endpoint.load_error.store(true, Ordering::Release);
        let input = Array4::<f32>::zeros((1, 3, 1, 1));
        for measured in [false, true] {
            let mut output = vec![9.0; 12];
            let (error, timings) = route
                .infer(anime_kind(), &input, &mut output, measured)
                .unwrap_err();
            assert_eq!(output, vec![9.0; 12]);
            assert!(error.to_string().contains("worker.load_model"));
            assert!(timings.model_load_ms.is_finite());
            if !measured {
                assert_eq!(timings.model_load_ms, 0.0);
            }
            assert_eq!(timings.ipc_roundtrip_ms, 0.0);
            assert_eq!(timings.shm_write_ms, 0.0);
            assert_eq!(timings.shm_read_ms, 0.0);
            assert!(timings.worker.is_none());
        }
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Attached);
    }

    enum FakeOutput {
        Legacy,
        Upscale,
    }

    struct FakeEndpoint {
        dead: AtomicBool,
        fail: AtomicBool,
        load_error: AtomicBool,
        sources: Arc<Mutex<Vec<TrtModelSource>>>,
        output: FakeOutput,
        on_drop: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    }

    impl FakeEndpoint {
        fn healthy() -> Arc<Self> {
            Arc::new(Self {
                dead: AtomicBool::new(false),
                fail: AtomicBool::new(false),
                load_error: AtomicBool::new(false),
                sources: Arc::new(Mutex::new(Vec::new())),
                output: FakeOutput::Legacy,
                on_drop: Mutex::new(None),
            })
        }

        fn kill(&self) {
            self.dead.store(true, Ordering::Release);
            self.fail.store(true, Ordering::Release);
        }
    }

    impl Drop for FakeEndpoint {
        fn drop(&mut self) {
            if let Some(on_drop) = self.on_drop.lock().unwrap().take() {
                on_drop();
            }
        }
    }

    impl TrtWorkerEndpoint for FakeEndpoint {
        fn load_model(&self, source: &TrtModelSource) -> Result<u64, String> {
            self.sources.lock().unwrap().push(source.clone());
            if self.dead.load(Ordering::Acquire) || self.load_error.load(Ordering::Acquire) {
                Err("fake dead worker".to_owned())
            } else {
                Ok(0)
            }
        }

        fn infer(
            &self,
            source: &TrtModelSource,
            input: &Array4<f32>,
            output: &mut Vec<f32>,
            measure_timings: bool,
        ) -> TrtInferenceResult<String> {
            let timings = if measure_timings {
                TrtInferenceTimings {
                    model_load_ms: 0.0,
                    shm_write_ms: 1.0,
                    ipc_roundtrip_ms: 7.0,
                    shm_read_ms: 2.0,
                    worker: Some(super::super::trt_worker_proto::WorkerInferBreakdown {
                        read_input_ms: 1.0,
                        tensor_build_ms: 1.0,
                        session_run_ms: 3.0,
                        extract_and_write_ms: 1.0,
                    }),
                }
            } else {
                TrtInferenceTimings::default()
            };
            if self.fail.load(Ordering::Acquire) {
                Err(("fake infer failure".to_owned(), timings))
            } else {
                if matches!(self.output, FakeOutput::Upscale) {
                    self.sources.lock().unwrap().push(source.clone());
                    let scale = super::super::upscale::mangajanai_scale_factor(source.kind())
                        .expect("MangaJaNai fixture") as usize;
                    let shape = input.shape();
                    let (height, width) = (shape[2] * scale, shape[3] * scale);
                    output.resize(3 * height * width, 0.0);
                    output.fill(0.0);
                    return Ok((vec![1, 3, height as i64, width as i64], timings));
                }
                output.resize(3, 0.0);
                output.fill(0.0);
                Ok((vec![1, 3, 1, 1], timings))
            }
        }

        fn diagnostic_data_dir(&self) -> Result<PathBuf, String> {
            Ok(PathBuf::from("fake-worker-data"))
        }

        fn is_dead(&self) -> bool {
            self.dead.load(Ordering::Acquire)
        }
    }

    enum FactoryOutcome {
        Success(Arc<FakeEndpoint>),
        Failure(WorkerStartFailureKind),
        Panic,
    }

    struct FakeFactory {
        starts: AtomicUsize,
        computations: AtomicUsize,
        outcomes: Mutex<VecDeque<FactoryOutcome>>,
        pack_status: Mutex<PackStatus>,
        engines: Mutex<BuiltinEngineSet>,
        compute_hook: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    }

    impl FakeFactory {
        fn new(outcomes: impl IntoIterator<Item = FactoryOutcome>) -> Arc<Self> {
            Arc::new(Self {
                starts: AtomicUsize::new(0),
                computations: AtomicUsize::new(0),
                outcomes: Mutex::new(outcomes.into_iter().collect()),
                pack_status: Mutex::new(PackStatus::Valid),
                engines: Mutex::new(BuiltinEngineSet::for_test(None)),
                compute_hook: Mutex::new(None),
            })
        }
    }

    impl TrtPoolFactory for FakeFactory {
        fn builtin_engine_set(&self) -> BuiltinEngineSet {
            self.computations.fetch_add(1, Ordering::AcqRel);
            let hook = self.compute_hook.lock().unwrap().clone();
            let engines = self.engines.lock().unwrap().clone();
            if let Some(hook) = hook {
                hook();
            }
            if self.pack_status() == PackStatus::Valid {
                engines
            } else {
                BuiltinEngineSet::default()
            }
        }

        fn pack_status(&self) -> PackStatus {
            self.pack_status.lock().unwrap().clone()
        }

        fn start(
            &self,
            _worker_exe: Option<&Path>,
            _upscale_resident_limit: Arc<AtomicU32>,
        ) -> Result<Arc<dyn TrtWorkerEndpoint>, WorkerStartError> {
            self.starts.fetch_add(1, Ordering::AcqRel);
            match self.outcomes.lock().unwrap().pop_front().unwrap() {
                FactoryOutcome::Success(endpoint) => Ok(endpoint),
                FactoryOutcome::Failure(kind) => {
                    Err(WorkerStartError::new(kind, format!("fake {kind:?}")))
                }
                FactoryOutcome::Panic => panic!("fake lifecycle panic"),
            }
        }
    }

    pub(super) struct InlineSpawner {
        failures_remaining: AtomicUsize,
        calls: AtomicUsize,
    }

    impl InlineSpawner {
        pub(super) fn success() -> Arc<Self> {
            Arc::new(Self {
                failures_remaining: AtomicUsize::new(0),
                calls: AtomicUsize::new(0),
            })
        }

        fn fail(count: usize) -> Arc<Self> {
            Arc::new(Self {
                failures_remaining: AtomicUsize::new(count),
                calls: AtomicUsize::new(0),
            })
        }
    }

    impl TrtTaskSpawner for InlineSpawner {
        fn spawn(&self, _name: &str, task: Box<dyn FnOnce() + Send>) -> std::io::Result<()> {
            self.calls.fetch_add(1, Ordering::AcqRel);
            if self
                .failures_remaining
                .try_update(Ordering::AcqRel, Ordering::Acquire, |remaining| {
                    remaining.checked_sub(1)
                })
                .is_ok()
            {
                Err(std::io::Error::other("fake task spawn failure"))
            } else {
                task();
                Ok(())
            }
        }
    }

    pub(super) struct QueuedSpawner {
        calls: AtomicUsize,
        tasks: Mutex<VecDeque<Box<dyn FnOnce() + Send>>>,
        changed: Condvar,
    }

    impl QueuedSpawner {
        pub(super) fn new() -> Arc<Self> {
            Arc::new(Self {
                calls: AtomicUsize::new(0),
                tasks: Mutex::new(VecDeque::new()),
                changed: Condvar::new(),
            })
        }

        pub(super) fn run_next(&self) {
            let task = self
                .tasks
                .lock()
                .unwrap()
                .pop_front()
                .expect("queued lifecycle task");
            task();
        }

        fn pending(&self) -> usize {
            self.tasks.lock().unwrap().len()
        }

        pub(super) fn wait_for_pending(&self, count: usize) {
            let tasks = self.tasks.lock().unwrap();
            let (tasks, _) = self
                .changed
                .wait_timeout_while(tasks, Duration::from_secs(1), |tasks| tasks.len() < count)
                .unwrap();
            assert_eq!(
                tasks.len(),
                count,
                "request must queue exactly the expected starts"
            );
        }
    }

    impl TrtTaskSpawner for QueuedSpawner {
        fn spawn(&self, _name: &str, task: Box<dyn FnOnce() + Send>) -> std::io::Result<()> {
            self.calls.fetch_add(1, Ordering::AcqRel);
            self.tasks.lock().unwrap().push_back(task);
            self.changed.notify_all();
            Ok(())
        }
    }

    fn anime_kind() -> ModelKind {
        ModelKind::UpscaleRealEsrganAnime6B
    }

    fn route(owner: &Arc<TrtWorkerLifecycleOwner>, kind: ModelKind) -> TrtInferenceRoute {
        route_source(owner, kind, None)
    }

    fn route_source(
        owner: &Arc<TrtWorkerLifecycleOwner>,
        kind: ModelKind,
        source: Option<&TrtModelSource>,
    ) -> TrtInferenceRoute {
        owner
            .request_route(kind, source, &AtomicBool::new(false))
            .unwrap()
    }

    fn spawn_request(
        owner: &Arc<TrtWorkerLifecycleOwner>,
    ) -> (
        Arc<AtomicBool>,
        mpsc::Receiver<Result<TrtInferenceRoute, AiError>>,
    ) {
        spawn_source_request(owner, anime_kind(), None)
    }

    fn spawn_source_request(
        owner: &Arc<TrtWorkerLifecycleOwner>,
        kind: ModelKind,
        source: Option<TrtModelSource>,
    ) -> (
        Arc<AtomicBool>,
        mpsc::Receiver<Result<TrtInferenceRoute, AiError>>,
    ) {
        let cancel = Arc::new(AtomicBool::new(false));
        let request_cancel = Arc::clone(&cancel);
        let owner = Arc::clone(owner);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let result = owner.request_route(kind, source.as_ref(), &request_cancel);
            tx.send(result).unwrap();
        });
        (cancel, rx)
    }

    fn assert_request_waiting(rx: &mpsc::Receiver<Result<TrtInferenceRoute, AiError>>) {
        assert!(matches!(
            rx.recv_timeout(Duration::from_millis(20)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
    }

    fn receive_route(rx: &mpsc::Receiver<Result<TrtInferenceRoute, AiError>>) -> TrtInferenceRoute {
        rx.recv_timeout(Duration::from_secs(1)).unwrap().unwrap()
    }

    #[test]
    fn deterministic_lazy_failure_is_terminal_for_all_later_demands() {
        let factory =
            FakeFactory::new([FactoryOutcome::Failure(WorkerStartFailureKind::RuntimeInit)]);
        let owner =
            TrtWorkerLifecycleOwner::new_for_test(factory.clone(), InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);

        assert!(!route(&owner, anime_kind()).uses_worker());
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Failed);
        for _ in 0..12 {
            assert!(!route(&owner, anime_kind()).uses_worker());
        }
        assert_eq!(factory.starts.load(Ordering::Acquire), 1);
        assert!(matches!(
            owner.take_notice().map(|notice| notice.kind),
            Some(WorkerNoticeKind::SpawnFailed(
                WorkerStartFailureKind::RuntimeInit
            ))
        ));
        assert!(owner.take_notice().is_none());
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Failed);
    }

    #[test]
    fn transient_start_gets_exactly_one_retry() {
        let factory = FakeFactory::new([
            FactoryOutcome::Failure(WorkerStartFailureKind::Transport),
            FactoryOutcome::Failure(WorkerStartFailureKind::Transport),
        ]);
        let owner =
            TrtWorkerLifecycleOwner::new_for_test(factory.clone(), InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);
        route(&owner, anime_kind());
        assert_eq!(factory.starts.load(Ordering::Acquire), 2);
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Failed);
    }

    #[test]
    fn task_panic_is_deterministic_and_not_retried() {
        let factory = FakeFactory::new([FactoryOutcome::Panic]);
        let owner =
            TrtWorkerLifecycleOwner::new_for_test(factory.clone(), InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);
        route(&owner, anime_kind());
        assert_eq!(factory.starts.load(Ordering::Acquire), 1);
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Failed);
        assert!(matches!(
            owner.take_notice().map(|notice| notice.kind),
            Some(WorkerNoticeKind::LifecycleFailed)
        ));
    }

    #[test]
    fn os_task_spawn_failure_uses_the_one_transient_retry() {
        let factory = FakeFactory::new([]);
        let spawner = InlineSpawner::fail(2);
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, spawner.clone());
        owner.configure_at_app_start(AiBackend::TensorRt);
        route(&owner, anime_kind());
        assert_eq!(spawner.calls.load(Ordering::Acquire), 2);
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Failed);
    }

    #[test]
    fn demand_api_cannot_rearm_failed_but_manual_restart_can() {
        let endpoint = FakeEndpoint::healthy();
        let factory = FakeFactory::new([
            FactoryOutcome::Failure(WorkerStartFailureKind::RuntimeInit),
            FactoryOutcome::Success(endpoint),
        ]);
        let owner =
            TrtWorkerLifecycleOwner::new_for_test(factory.clone(), InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);
        route(&owner, anime_kind());
        let failed = owner.snapshot();
        for _ in 0..4 {
            route(&owner, anime_kind());
        }
        assert_eq!(owner.snapshot(), failed);
        assert_eq!(factory.starts.load(Ordering::Acquire), 1);
        assert!(owner.manual_restart(failed.revision));
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Attached);
        assert_eq!(factory.starts.load(Ordering::Acquire), 2);
    }

    #[test]
    fn explicit_transition_clears_owner_notice_and_rejects_stale_banner_revision() {
        let factory =
            FakeFactory::new([FactoryOutcome::Failure(WorkerStartFailureKind::RuntimeInit)]);
        let owner =
            TrtWorkerLifecycleOwner::new_for_test(factory.clone(), InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);
        route(&owner, anime_kind());
        let notice = owner.take_notice().expect("terminal failure notice");

        owner.select_backend(AiBackend::DirectMl);

        assert!(owner.take_notice().is_none());
        assert!(!owner.manual_restart(notice.revision));
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Disabled);
        assert_eq!(factory.starts.load(Ordering::Acquire), 1);
    }

    #[test]
    fn successful_pack_install_rearm_clears_notice_and_invalidates_old_banner() {
        let factory = FakeFactory::new([
            FactoryOutcome::Failure(WorkerStartFailureKind::RuntimeInit),
            FactoryOutcome::Success(FakeEndpoint::healthy()),
        ]);
        let owner =
            TrtWorkerLifecycleOwner::new_for_test(factory.clone(), InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);
        route(&owner, anime_kind());
        let notice = owner.take_notice().expect("terminal failure notice");

        owner.pack_installed();

        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Attached);
        assert!(owner.take_notice().is_none());
        assert!(!owner.manual_restart(notice.revision));
        assert_eq!(factory.starts.load(Ordering::Acquire), 2);
    }

    #[test]
    fn ai_1125_dead_endpoint_next_request_uses_new_pool_and_valid_output() {
        let first = FakeEndpoint::healthy();
        let second = FakeEndpoint::healthy();
        let factory = FakeFactory::new([
            FactoryOutcome::Success(first.clone()),
            FactoryOutcome::Success(second),
        ]);
        let owner =
            TrtWorkerLifecycleOwner::new_for_test(factory.clone(), InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);
        let old = route(&owner, anime_kind());
        let old_id = old.pool_id().unwrap();
        first.kill();
        let input = Array4::<f32>::zeros((1, 3, 1, 1));
        let mut output = vec![99.0; 3];
        assert!(old.infer(anime_kind(), &input, &mut output, false).is_err());
        let next = route(&owner, anime_kind());
        assert_ne!(next.pool_id(), Some(old_id));
        let (shape, _) = next
            .infer(anime_kind(), &input, &mut output, false)
            .unwrap();
        assert_eq!(shape, vec![1, 3, 1, 1]);
        assert_eq!(output, vec![0.0; 3]);
        assert_eq!(factory.starts.load(Ordering::Acquire), 2);
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Attached);
    }

    #[test]
    fn first_three_matching_deaths_restart_and_fourth_is_terminal() {
        let endpoints: Vec<_> = (0..4).map(|_| FakeEndpoint::healthy()).collect();
        let factory = FakeFactory::new(endpoints.iter().cloned().map(FactoryOutcome::Success));
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);
        route(&owner, anime_kind());

        for endpoint in endpoints.iter().take(3) {
            let route = route(&owner, anime_kind());
            assert!(route.uses_worker());
            endpoint.kill();
            let input = Array4::<f32>::zeros((1, 3, 1, 1));
            assert!(
                route
                    .infer(anime_kind(), &input, &mut Vec::new(), false)
                    .is_err()
            );
            assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Attached);
        }

        let fourth = route(&owner, anime_kind());
        endpoints[3].kill();
        let input = Array4::<f32>::zeros((1, 3, 1, 1));
        assert!(
            fourth
                .infer(anime_kind(), &input, &mut Vec::new(), false)
                .is_err()
        );
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Failed);
        assert!(matches!(
            owner.take_notice().map(|notice| notice.kind),
            Some(WorkerNoticeKind::DiedDuringInfer)
        ));
    }

    #[test]
    fn stale_old_pool_death_does_not_detach_the_new_pool() {
        let old = FakeEndpoint::healthy();
        let new = FakeEndpoint::healthy();
        let factory = FakeFactory::new([
            FactoryOutcome::Success(old.clone()),
            FactoryOutcome::Success(new),
        ]);
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);
        route(&owner, anime_kind());
        let old_route = route(&owner, anime_kind());
        let old_id = old_route.pool_id().unwrap();

        owner.select_backend(AiBackend::TensorRt);
        let new_route = route(&owner, anime_kind());
        assert_ne!(new_route.pool_id(), Some(old_id));
        old.kill();
        let input = Array4::<f32>::zeros((1, 3, 1, 1));
        assert!(
            old_route
                .infer(anime_kind(), &input, &mut Vec::new(), false)
                .is_err()
        );
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Attached);
        assert_eq!(route(&owner, anime_kind()).pool_id(), new_route.pool_id());
    }

    #[test]
    fn backend_change_rejects_stale_start_completion() {
        let old = FakeEndpoint::healthy();
        let new = FakeEndpoint::healthy();
        let factory = FakeFactory::new([FactoryOutcome::Success(new)]);
        let spawner = QueuedSpawner::new();
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory.clone(), spawner.clone());
        owner.configure_at_app_start(AiBackend::TensorRt);

        let (_, request) = spawn_request(&owner);
        spawner.wait_for_pending(1);
        assert_request_waiting(&request);
        let (old_ticket, old_activity) = {
            let inner = owner.inner.lock().unwrap();
            let ticket = match &inner.state {
                TrtWorkerState::Starting { ticket, .. } => *ticket,
                _ => panic!("lazy demand must publish a start ticket"),
            };
            (ticket, inner.retire_group.begin().unwrap())
        };
        let old_revision = owner.snapshot().revision;
        owner.select_backend(AiBackend::TensorRt);
        let new_revision = owner.snapshot().revision;
        assert_ne!(new_revision, old_revision);
        assert_eq!(spawner.pending(), 2);

        owner.ensure_reaper().unwrap();
        owner.complete_attempt(old_ticket, TrtStartOutcome::Started(old), old_activity);
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Starting);
        assert_eq!(owner.snapshot().revision, new_revision);
        assert_request_waiting(&request);
        spawner.run_next();
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Starting);
        assert_eq!(owner.snapshot().revision, new_revision);
        spawner.run_next();
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Attached);
        assert_eq!(owner.snapshot().revision, new_revision);
        assert_eq!(factory.starts.load(Ordering::Acquire), 1);
        assert!(receive_route(&request).uses_worker());
    }

    #[test]
    fn backend_off_cancels_queued_start_and_transient_retry() {
        let factory =
            FakeFactory::new([FactoryOutcome::Failure(WorkerStartFailureKind::Transport)]);
        let spawner = QueuedSpawner::new();
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory.clone(), spawner.clone());
        owner.configure_at_app_start(AiBackend::TensorRt);
        let (_, request) = spawn_request(&owner);
        spawner.wait_for_pending(1);
        spawner.run_next();
        assert_eq!(factory.starts.load(Ordering::Acquire), 1);
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Starting);
        assert_eq!(spawner.pending(), 1, "transient retry is queued");
        assert_request_waiting(&request);

        owner.select_backend(AiBackend::DirectMl);
        let disabled = owner.snapshot();
        assert!(!receive_route(&request).uses_worker());
        spawner.run_next();
        assert_eq!(owner.snapshot(), disabled);
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Disabled);
        assert_eq!(factory.starts.load(Ordering::Acquire), 1);
        assert!(owner.take_notice().is_none());
    }

    #[test]
    fn request_route_waits_for_attach_and_keeps_its_lease_after_backend_change() {
        let endpoint = FakeEndpoint::healthy();
        let factory = FakeFactory::new([FactoryOutcome::Success(endpoint)]);
        let spawner = QueuedSpawner::new();
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, spawner.clone());
        owner.configure_at_app_start(AiBackend::TensorRt);
        let eligible_generation = owner.route_generation(anime_kind(), None);

        let (_, request) = spawn_request(&owner);
        spawner.wait_for_pending(1);
        assert_request_waiting(&request);
        spawner.run_next();
        let mut attached_route = receive_route(&request);
        assert!(attached_route.uses_worker());
        let acquired_generation = attached_route.generation();
        assert_eq!(
            acquired_generation,
            owner.route_generation(anime_kind(), None)
        );
        assert_ne!(acquired_generation, eligible_generation);
        owner.select_backend(AiBackend::DirectMl);
        assert!(attached_route.uses_worker());
        assert!(!route(&owner, anime_kind()).uses_worker());
        assert_ne!(
            acquired_generation,
            owner.route_generation(anime_kind(), None)
        );
        attached_route.fall_back_to_direct_ml();
        assert!(!attached_route.uses_worker());
        assert_eq!(attached_route.generation(), acquired_generation);
        owner.retire();
        drop(owner);
        assert_eq!(attached_route.generation(), acquired_generation);
    }

    #[test]
    fn request_route_waits_through_transient_retry_to_success_or_final_failure() {
        for succeeds in [true, false] {
            let last = if succeeds {
                FactoryOutcome::Success(FakeEndpoint::healthy())
            } else {
                FactoryOutcome::Failure(WorkerStartFailureKind::Transport)
            };
            let factory = FakeFactory::new([
                FactoryOutcome::Failure(WorkerStartFailureKind::Transport),
                last,
            ]);
            let spawner = QueuedSpawner::new();
            let owner = TrtWorkerLifecycleOwner::new_for_test(factory.clone(), spawner.clone());
            owner.configure_at_app_start(AiBackend::TensorRt);
            let (_, request) = spawn_request(&owner);
            spawner.wait_for_pending(1);
            assert_request_waiting(&request);
            spawner.run_next();
            assert_request_waiting(&request);
            assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Starting);
            spawner.run_next();
            let acquired_route = receive_route(&request);
            assert_eq!(acquired_route.uses_worker(), succeeds);
            assert_eq!(
                acquired_route.generation(),
                owner.route_generation(anime_kind(), None)
            );
            assert_eq!(factory.starts.load(Ordering::Acquire), 2);
        }
    }

    #[test]
    fn request_route_waits_for_infer_death_retry() {
        let first = FakeEndpoint::healthy();
        let factory = FakeFactory::new([
            FactoryOutcome::Success(first.clone()),
            FactoryOutcome::Success(FakeEndpoint::healthy()),
        ]);
        let spawner = QueuedSpawner::new();
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory.clone(), spawner.clone());
        owner.select_backend(AiBackend::TensorRt);
        spawner.run_next();
        let old_route = route(&owner, anime_kind());
        let old_id = old_route.pool_id();
        first.kill();
        assert!(
            old_route
                .infer(
                    anime_kind(),
                    &Array4::zeros((1, 3, 1, 1)),
                    &mut Vec::new(),
                    false
                )
                .is_err()
        );
        assert!(matches!(
            owner.inner.lock().unwrap().state,
            TrtWorkerState::Starting {
                ticket: TrtStartTicket {
                    cause: TrtStartCause::InferDeathRetry,
                    ..
                },
                ..
            }
        ));
        let (_, request) = spawn_request(&owner);
        assert_request_waiting(&request);
        assert_eq!(spawner.pending(), 1);
        spawner.run_next();
        let new_route = receive_route(&request);
        assert!(new_route.uses_worker());
        assert_ne!(new_route.pool_id(), old_id);
        assert_eq!(factory.starts.load(Ordering::Acquire), 2);
    }

    #[test]
    fn request_route_retire_releases_waiter_before_queued_start_completes() {
        let factory = FakeFactory::new([]);
        let spawner = QueuedSpawner::new();
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory.clone(), spawner.clone());
        owner.configure_at_app_start(AiBackend::TensorRt);
        let (_, request) = spawn_request(&owner);
        spawner.wait_for_pending(1);
        assert_request_waiting(&request);
        owner.retire();
        assert!(!receive_route(&request).uses_worker());
        spawner.run_next();
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Disabled);
        assert_eq!(factory.starts.load(Ordering::Acquire), 0);
    }

    #[test]
    fn request_route_missing_pack_stays_eligible_without_starting_worker() {
        let factory = FakeFactory::new([]);
        *factory.pack_status.lock().unwrap() = PackStatus::Missing;
        let spawner = QueuedSpawner::new();
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory.clone(), spawner.clone());
        owner.configure_at_app_start(AiBackend::TensorRt);
        assert!(!route(&owner, anime_kind()).uses_worker());
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Eligible);
        assert_eq!(spawner.pending(), 0);
        assert_eq!(factory.starts.load(Ordering::Acquire), 0);
        assert!(!route(&owner, anime_kind()).uses_worker());
        assert_eq!(factory.computations.load(Ordering::Acquire), 1);
    }

    #[test]
    fn request_route_terminal_states_do_not_compute_builtin_engines() {
        for terminal in ["direct_ml", "uninstalling", "failed", "retired"] {
            let factory =
                FakeFactory::new([FactoryOutcome::Failure(WorkerStartFailureKind::RuntimeInit)]);
            let owner =
                TrtWorkerLifecycleOwner::new_for_test(factory.clone(), InlineSpawner::success());
            owner.configure_at_app_start(if terminal == "direct_ml" {
                AiBackend::DirectMl
            } else {
                AiBackend::TensorRt
            });
            let _permit = match terminal {
                "uninstalling" => owner.begin_pack_uninstall(),
                "failed" => {
                    assert!(!route(&owner, anime_kind()).uses_worker());
                    owner.replace_builtin_engine_set(None);
                    None
                }
                "retired" => {
                    owner.retire();
                    None
                }
                _ => None,
            };
            factory.computations.store(0, Ordering::Release);
            let before = owner.snapshot();
            let starts = factory.starts.load(Ordering::Acquire);
            let manga_kind = ModelKind::UpscaleMangaJaNai2x1200p;
            let source = manga_source(manga_kind, "admitted");
            for _ in 0..3 {
                assert!(!route(&owner, anime_kind()).uses_worker());
                assert!(!route_source(&owner, manga_kind, Some(&source)).uses_worker());
                assert!(!route(&owner, ModelKind::SubjectMatte).uses_worker());
            }
            assert_eq!(
                factory.computations.load(Ordering::Acquire),
                0,
                "{terminal}"
            );
            assert_eq!(factory.starts.load(Ordering::Acquire), starts);
            assert_eq!(owner.snapshot(), before);
            assert!(owner.builtin_engine_set().is_none());
        }
    }

    #[test]
    fn request_route_nonbuiltin_models_do_not_compute_builtin_engines() {
        let factory = FakeFactory::new([FactoryOutcome::Success(FakeEndpoint::healthy())]);
        let spawner = QueuedSpawner::new();
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory.clone(), spawner.clone());
        owner.configure_at_app_start(AiBackend::TensorRt);
        assert!(!route(&owner, ModelKind::SubjectMatte).uses_worker());
        let kind = ModelKind::UpscaleMangaJaNai2x1200p;
        assert!(!route(&owner, kind).uses_worker());
        let source = manga_source(kind, "admitted");
        let (_, request) = spawn_source_request(&owner, kind, Some(source.clone()));
        spawner.wait_for_pending(1);
        assert_request_waiting(&request);
        assert_eq!(factory.computations.load(Ordering::Acquire), 0);
        spawner.run_next();
        assert!(receive_route(&request).uses_worker());
        assert_eq!(factory.computations.load(Ordering::Acquire), 1);
        owner.replace_builtin_engine_set(None);
        assert!(route_source(&owner, kind, Some(&source)).uses_worker());
        assert_eq!(factory.computations.load(Ordering::Acquire), 1);
    }

    #[test]
    fn explicit_start_and_manga_demand_disable_unavailable_pack_without_worker_start() {
        for status in [
            PackStatus::Missing,
            PackStatus::Stale(2),
            PackStatus::Corrupt("broken".into()),
        ] {
            for manga_demand in [false, true] {
                let factory = FakeFactory::new([]);
                *factory.pack_status.lock().unwrap() = status.clone();
                let spawner = QueuedSpawner::new();
                let owner = TrtWorkerLifecycleOwner::new_for_test(factory.clone(), spawner.clone());
                owner.configure_at_app_start(AiBackend::TensorRt);
                let request = if manga_demand {
                    let kind = ModelKind::UpscaleMangaJaNai2x1200p;
                    let (_, request) =
                        spawn_source_request(&owner, kind, Some(manga_source(kind, "admitted")));
                    spawner.wait_for_pending(1);
                    assert_request_waiting(&request);
                    Some(request)
                } else {
                    owner.select_backend(AiBackend::TensorRt);
                    None
                };
                assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Starting);
                spawner.run_next();
                if let Some(request) = request {
                    assert!(!receive_route(&request).uses_worker());
                }
                assert!(matches!(
                    &owner.inner.lock().unwrap().state,
                    TrtWorkerState::Disabled {
                        reason: TrtDisabledReason::PackUnavailable(actual),
                        ..
                    } if *actual == status
                ));
                assert!(!route(&owner, anime_kind()).uses_worker());
                assert_eq!(factory.computations.load(Ordering::Acquire), 1);
                assert_eq!(factory.starts.load(Ordering::Acquire), 0);
            }
        }
    }

    #[test]
    fn explicit_restart_invalidates_empty_cache_and_waits_for_fresh_engines() {
        for manual in [false, true] {
            let factory = FakeFactory::new([
                FactoryOutcome::Failure(WorkerStartFailureKind::RuntimeInit),
                FactoryOutcome::Success(FakeEndpoint::healthy()),
            ]);
            let spawner = QueuedSpawner::new();
            let owner = TrtWorkerLifecycleOwner::new_for_test(factory.clone(), spawner.clone());
            owner.configure_at_app_start(AiBackend::TensorRt);
            owner.select_backend(AiBackend::TensorRt);
            spawner.run_next();
            let failed = owner.snapshot();
            assert_eq!(failed.phase, TrtWorkerPhase::Failed);
            owner.pack_updated(BuiltinEngineSet::default());
            let old_epoch = owner.builtin_engine_epoch();
            *factory.engines.lock().unwrap() = BuiltinEngineSet::for_test(Some(2));
            if manual {
                assert!(owner.manual_restart(failed.revision));
            } else {
                owner.select_backend(AiBackend::TensorRt);
            }
            assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Starting);
            assert!(owner.builtin_engine_set().is_none());
            assert_ne!(owner.builtin_engine_epoch(), old_epoch);
            owner.publish_builtin_engine_set(old_epoch, BuiltinEngineSet::default());
            assert!(
                owner.builtin_engine_set().is_none(),
                "pre-restart computation is stale"
            );
            let (_, request) = spawn_source_request(&owner, ModelKind::UpscaleNomosUni2x, None);
            assert_request_waiting(&request);
            spawner.run_next();
            assert!(receive_route(&request).uses_worker());
            assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Attached);
            assert_eq!(factory.starts.load(Ordering::Acquire), 2);
        }
    }

    #[test]
    fn request_route_cancel_returns_without_notification_and_shared_start_continues() {
        let manga_kind = ModelKind::UpscaleMangaJaNai2x1200p;
        for (kind, source) in [
            (anime_kind(), None),
            (manga_kind, Some(manga_source(manga_kind, "admitted"))),
        ] {
            let factory = FakeFactory::new([FactoryOutcome::Success(FakeEndpoint::healthy())]);
            let spawner = QueuedSpawner::new();
            let owner = TrtWorkerLifecycleOwner::new_for_test(factory.clone(), spawner.clone());
            owner.configure_at_app_start(AiBackend::TensorRt);
            let (cancel, request) = spawn_source_request(&owner, kind, source.clone());
            spawner.wait_for_pending(1);
            assert_request_waiting(&request);
            cancel.store(true, Ordering::Release);
            assert!(matches!(
                request.recv_timeout(Duration::from_secs(1)).unwrap(),
                Err(AiError::Cancelled)
            ));
            assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Starting);
            let (_, next_request) = spawn_source_request(&owner, kind, source.clone());
            assert_request_waiting(&next_request);
            assert_eq!(spawner.pending(), 1, "all waiters share one start");
            spawner.run_next();
            assert!(receive_route(&next_request).uses_worker());
            assert_eq!(factory.starts.load(Ordering::Acquire), 1);
        }
    }

    #[test]
    fn request_route_cancel_wins_when_attach_or_failure_becomes_available() {
        let manga_kind = ModelKind::UpscaleMangaJaNai2x1200p;
        for (kind, source) in [
            (anime_kind(), None),
            (manga_kind, Some(manga_source(manga_kind, "admitted"))),
        ] {
            // Hold the owner mutex while publishing both conditions, so the waiter must
            // observe cancellation and the lifecycle terminal in the same iteration.
            for succeeds in [true, false] {
                let factory = FakeFactory::new([]);
                let spawner = QueuedSpawner::new();
                let owner = TrtWorkerLifecycleOwner::new_for_test(factory.clone(), spawner.clone());
                owner.configure_at_app_start(AiBackend::TensorRt);
                let (cancel, request) = spawn_source_request(&owner, kind, source.clone());
                spawner.wait_for_pending(1);
                assert_request_waiting(&request);
                owner.ensure_reaper().unwrap();
                {
                    let mut inner = owner.inner.lock().unwrap();
                    let revision = inner.state.revision();
                    if succeeds {
                        let pool_id = inner.allocate_pool_id();
                        let pool = TrtAttachedPool::new(
                            FakeEndpoint::healthy(),
                            inner.retire_group.begin().unwrap(),
                            owner.reaper_sender().unwrap(),
                        );
                        inner.state = TrtWorkerState::Attached {
                            revision,
                            pool_id,
                            pool,
                            budget: TrtRecoveryBudget::default(),
                        };
                    } else {
                        TrtWorkerLifecycleOwner::publish_failed(
                            &mut inner,
                            revision,
                            TrtLifecycleFailure::Start(WorkerStartError::new(
                                WorkerStartFailureKind::RuntimeInit,
                                "racing failure".to_owned(),
                            )),
                        );
                    }
                    cancel.store(true, Ordering::Release);
                }
                owner.changed.notify_all();
                assert!(matches!(
                    request.recv_timeout(Duration::from_secs(1)).unwrap(),
                    Err(AiError::Cancelled)
                ));
                assert_eq!(
                    owner.snapshot().phase,
                    if succeeds {
                        TrtWorkerPhase::Attached
                    } else {
                        TrtWorkerPhase::Failed
                    }
                );
                spawner.run_next();
                assert_eq!(factory.starts.load(Ordering::Acquire), 0);
            }
        }
    }

    #[test]
    fn request_route_already_cancelled_never_starts_eligible_or_non_pack_models() {
        let factory = FakeFactory::new([]);
        let spawner = QueuedSpawner::new();
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory.clone(), spawner.clone());
        owner.configure_at_app_start(AiBackend::TensorRt);
        for kind in [anime_kind(), ModelKind::UpscaleRealEsrGeneralV3] {
            assert!(matches!(
                owner.request_route(kind, None, &AtomicBool::new(true)),
                Err(AiError::Cancelled)
            ));
        }
        for entry in crate::mangajanai_addon::MODELS {
            let source = manga_source(entry.kind, "admitted");
            assert!(matches!(
                owner.request_route(entry.kind, Some(&source), &AtomicBool::new(true)),
                Err(AiError::Cancelled)
            ));
        }
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Eligible);
        assert_eq!(spawner.pending(), 0);
        assert_eq!(factory.starts.load(Ordering::Acquire), 0);
    }

    #[test]
    fn request_route_wait_records_each_terminal_once_in_log_and_perf() {
        const CHILD_ENV: &str = "MIV_TRT_ROUTE_WAIT_PERF_CHILD";
        if std::env::var_os(CHILD_ENV).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "ai::trt_worker_lifecycle::tests::request_route_wait_records_each_terminal_once_in_log_and_perf", "--nocapture"])
                .env(CHILD_ENV, "1")
                .output().unwrap();
            assert!(
                output.status.success(),
                "isolated route wait diagnostics failed:\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let writer = crate::log_writer::test_support::writer(temp.path(), 128, 128 * 1024);
        crate::log_writer::test_support::install_global(&writer);
        for outcome in ["trt", "direct_ml", "cancelled"] {
            let factory = FakeFactory::new([if outcome == "direct_ml" {
                FactoryOutcome::Failure(WorkerStartFailureKind::RuntimeInit)
            } else {
                FactoryOutcome::Success(FakeEndpoint::healthy())
            }]);
            let spawner = QueuedSpawner::new();
            let owner = TrtWorkerLifecycleOwner::new_for_test(factory, spawner.clone());
            owner.configure_at_app_start(AiBackend::TensorRt);
            let (cancel, request) = spawn_request(&owner);
            spawner.wait_for_pending(1);
            assert_request_waiting(&request);
            if outcome == "cancelled" {
                cancel.store(true, Ordering::Release);
                assert!(matches!(
                    request.recv_timeout(Duration::from_secs(1)).unwrap(),
                    Err(AiError::Cancelled)
                ));
                assert!(matches!(
                    owner.request_route(anime_kind(), None, &cancel),
                    Err(AiError::Cancelled)
                ));
                spawner.run_next();
            } else {
                spawner.run_next();
                assert_eq!(receive_route(&request).uses_worker(), outcome == "trt");
                // A subsequent immediate route must not emit another wait record.
                assert_eq!(route(&owner, anime_kind()).uses_worker(), outcome == "trt");
            }
        }
        assert!(writer.shutdown());
        let normal = std::fs::read_to_string(temp.path().join("mimageviewer.log")).unwrap();
        let waits: Vec<_> = normal
            .lines()
            .filter(|line| line.contains("[AI] TRT route wait:"))
            .collect();
        assert_eq!(waits.len(), 3);
        let events: Vec<serde_json::Value> =
            std::fs::read_to_string(temp.path().join("perf_events.jsonl"))
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .filter(|event: &serde_json::Value| {
                    event["cat"] == "ai" && event["kind"] == "trt_route_wait"
                })
                .collect();
        assert_eq!(events.len(), 3);
        for ((event, normal), (outcome, reason)) in events.iter().zip(waits).zip([
            ("trt", crate::safe_format!("attached")),
            (
                "direct_ml",
                crate::safe_format!(
                    "start failed: kind=RuntimeInit detail_chars={}",
                    "fake RuntimeInit".chars().count()
                ),
            ),
            ("cancelled", crate::safe_format!("cancelled")),
        ]) {
            assert_eq!(event["result"], outcome);
            assert_eq!(event["reason"], reason.as_str());
            assert!(event["wait_ms"].as_f64().unwrap() >= 0.0);
            assert!(normal.contains(crate::safe_format!("-> {outcome} ({reason})").as_str()));
        }
    }

    #[test]
    fn successful_inference_resets_the_infer_death_recovery_budget() {
        let endpoints: Vec<_> = (0..5).map(|_| FakeEndpoint::healthy()).collect();
        let factory = FakeFactory::new(endpoints.iter().cloned().map(FactoryOutcome::Success));
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);
        route(&owner, anime_kind());
        let input = Array4::<f32>::zeros((1, 3, 1, 1));

        let first = route(&owner, anime_kind());
        endpoints[0].kill();
        assert!(
            first
                .infer(anime_kind(), &input, &mut Vec::new(), false)
                .is_err()
        );
        let recovered = route(&owner, anime_kind());
        assert!(
            recovered
                .infer(anime_kind(), &input, &mut Vec::new(), false)
                .is_ok()
        );

        for endpoint in endpoints.iter().skip(1).take(3) {
            let route = route(&owner, anime_kind());
            endpoint.kill();
            assert!(
                route
                    .infer(anime_kind(), &input, &mut Vec::new(), false)
                    .is_err()
            );
            assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Attached);
        }
        let fourth_after_success = route(&owner, anime_kind());
        endpoints[4].kill();
        assert!(
            fourth_after_success
                .infer(anime_kind(), &input, &mut Vec::new(), false)
                .is_err()
        );
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Failed);
    }

    #[test]
    fn route_generation_is_read_only_and_changes_with_pool_identity() {
        let first = FakeEndpoint::healthy();
        let second = FakeEndpoint::healthy();
        let factory = FakeFactory::new([
            FactoryOutcome::Success(first),
            FactoryOutcome::Success(second),
        ]);
        let spawner = QueuedSpawner::new();
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory.clone(), spawner.clone());
        owner.configure_at_app_start(AiBackend::TensorRt);

        let eligible = owner.route_generation(anime_kind(), None);
        assert_eq!(factory.starts.load(Ordering::Acquire), 0);
        assert_eq!(spawner.pending(), 0);
        assert_eq!(owner.route_generation(anime_kind(), None), eligible);

        let (_, request) = spawn_request(&owner);
        spawner.wait_for_pending(1);
        spawner.run_next();
        drop(receive_route(&request));
        let attached = owner.route_generation(anime_kind(), None);
        assert_ne!(attached.digest_bytes(), eligible.digest_bytes());
        owner.select_backend(AiBackend::TensorRt);
        spawner.run_next();
        let replaced = owner.route_generation(anime_kind(), None);
        assert_ne!(replaced.digest_bytes(), attached.digest_bytes());
    }

    #[test]
    fn direct_ml_route_generation_captures_the_terminal_revision() {
        let factory = FakeFactory::new([]);
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);
        let outside_pack = ModelKind::UpscaleRealEsrGeneralV3;
        let outside_route = route(&owner, outside_pack);
        assert_eq!(
            outside_route.generation(),
            TrtRouteGeneration::DirectMl {
                revision: owner.snapshot().revision,
            }
        );

        owner.select_backend(AiBackend::DirectMl);
        let disabled_route = route(&owner, anime_kind());
        let disabled_generation = disabled_route.generation();
        assert_eq!(
            disabled_generation,
            TrtRouteGeneration::DirectMl {
                revision: owner.snapshot().revision,
            }
        );
        assert_ne!(disabled_generation, outside_route.generation());
        owner.retire();
        drop(owner);
        assert_eq!(disabled_route.generation(), disabled_generation);
    }

    #[test]
    fn idle_release_1308_requires_no_route_and_restarts_with_model_load() {
        let first = FakeEndpoint::healthy();
        let second = FakeEndpoint::healthy();
        let old_endpoint = Arc::downgrade(&first);
        let (dropped_tx, dropped_rx) = mpsc::channel();
        *first.on_drop.lock().unwrap() = Some(Box::new(move || {
            dropped_tx.send(()).unwrap();
        }));
        let factory = FakeFactory::new([
            FactoryOutcome::Success(first),
            FactoryOutcome::Success(second.clone()),
        ]);
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);
        let tracker = owner.ai_use_tracker();
        let request = route(&owner, anime_kind());
        tracker.request_early_release();
        assert!(!tracker.consume_release_for_test());
        assert!(!owner.release_idle_worker());
        drop(request);
        assert!(tracker.consume_release_for_test());
        assert!(owner.release_idle_worker());
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Eligible);

        dropped_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(old_endpoint.upgrade().is_none());
        let next = route(&owner, anime_kind());
        assert!(next.uses_worker());
        assert!(second.sources.lock().unwrap().is_empty());
        next.infer(
            anime_kind(),
            &Array4::zeros((1, 3, 1, 1)),
            &mut Vec::new(),
            false,
        )
        .unwrap();
        assert_eq!(second.sources.lock().unwrap().len(), 1);
    }

    #[test]
    fn idle_release_1308_generation_survives_restart_and_start_retry() {
        let factory = FakeFactory::new([
            FactoryOutcome::Success(FakeEndpoint::healthy()),
            FactoryOutcome::Failure(WorkerStartFailureKind::ProcessSpawn),
            FactoryOutcome::Success(FakeEndpoint::healthy()),
        ]);
        let spawner = QueuedSpawner::new();
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory.clone(), spawner.clone());
        owner.select_backend(AiBackend::TensorRt);
        let tracker = owner.ai_use_tracker();
        assert_eq!(tracker.active_count_for_test(), 1);
        tracker.request_early_release();
        assert!(
            !tracker.consume_release_for_test(),
            "queued start owns AI use"
        );
        spawner.run_next();
        assert_eq!(tracker.active_count_for_test(), 0);
        let first = route(&owner, anime_kind());
        assert_eq!(tracker.active_count_for_test(), 1);
        let generation = first.generation();
        drop(first);
        assert!(tracker.consume_release_for_test());
        assert!(owner.release_idle_worker());
        assert_eq!(owner.route_generation(anime_kind(), None), generation);
        let outside = ModelKind::InpaintMiGan;
        assert!(matches!(
            owner.route_generation(outside, None),
            TrtRouteGeneration::DirectMl { .. }
        ));
        let (_, request) = spawn_request(&owner);
        spawner.wait_for_pending(1);
        assert_eq!(owner.route_generation(anime_kind(), None), generation);
        assert!(!owner.release_idle_worker());
        spawner.run_next();
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Starting);
        assert_eq!(owner.route_generation(anime_kind(), None), generation);
        assert!(!owner.release_idle_worker());
        spawner.run_next();
        let replacement = receive_route(&request);
        assert_eq!(replacement.generation(), generation);
        assert_eq!(factory.starts.load(Ordering::Acquire), 3);
    }

    #[test]
    fn idle_release_1308_rejects_new_use_after_release_decision() {
        let factory = FakeFactory::new([FactoryOutcome::Success(FakeEndpoint::healthy())]);
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, InlineSpawner::success());
        owner.select_backend(AiBackend::TensorRt);
        let tracker = owner.ai_use_tracker();
        tracker.request_early_release();
        assert!(tracker.consume_release_for_test());
        drop(route(&owner, anime_kind()));
        assert!(
            !owner.release_idle_worker(),
            "completed new use invalidates old decision"
        );
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Attached);
        tracker.request_early_release();
        assert!(tracker.consume_release_for_test());
        let pool = {
            let inner = owner.inner.lock().unwrap();
            match &inner.state {
                TrtWorkerState::Attached { pool, .. } => Arc::clone(pool),
                _ => unreachable!(),
            }
        };
        assert!(
            !owner.release_idle_worker(),
            "pool reference protects independently"
        );
        drop(pool);
        assert!(owner.release_idle_worker());
    }

    #[test]
    fn idle_release_1308_generation_is_reset_by_backend_change_or_death() {
        let first = FakeEndpoint::healthy();
        let factory = FakeFactory::new([
            FactoryOutcome::Success(first.clone()),
            FactoryOutcome::Success(FakeEndpoint::healthy()),
            FactoryOutcome::Success(FakeEndpoint::healthy()),
        ]);
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, InlineSpawner::success());
        owner.select_backend(AiBackend::TensorRt);
        let request = route(&owner, anime_kind());
        let initial = request.generation();
        first.kill();
        assert!(
            request
                .infer(
                    anime_kind(),
                    &Array4::zeros((1, 3, 1, 1)),
                    &mut Vec::new(),
                    false,
                )
                .is_err()
        );
        drop(request);
        let after_death = route(&owner, anime_kind());
        assert_ne!(after_death.generation(), initial);
        let resumed = after_death.generation();
        drop(after_death);
        let tracker = owner.ai_use_tracker();
        tracker.request_early_release();
        assert!(tracker.consume_release_for_test());
        assert!(owner.release_idle_worker());
        owner.select_backend(AiBackend::DirectMl);
        owner.select_backend(AiBackend::TensorRt);
        assert_ne!(route(&owner, anime_kind()).generation(), resumed);
    }

    #[test]
    fn idle_release_1308_uninstall_waits_for_reaper_child_termination() {
        let endpoint = FakeEndpoint::healthy();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (finish_tx, finish_rx) = mpsc::channel();
        *endpoint.on_drop.lock().unwrap() = Some(Box::new(move || {
            entered_tx.send(()).unwrap();
            finish_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        }));
        let factory = FakeFactory::new([FactoryOutcome::Success(endpoint)]);
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, InlineSpawner::success());
        owner.select_backend(AiBackend::TensorRt);
        let tracker = owner.ai_use_tracker();
        tracker.request_early_release();
        assert!(tracker.consume_release_for_test());
        assert!(owner.release_idle_worker());
        entered_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let permit = owner.begin_pack_uninstall().unwrap();
        assert!(!owner.release_idle_worker());
        let (wait_started_tx, wait_started_rx) = mpsc::channel();
        permit
            .retire_barrier
            .group
            .state
            .lock()
            .unwrap()
            .wait_started = Some(wait_started_tx);
        let (done_tx, done_rx) = mpsc::channel();
        let join = std::thread::spawn(move || {
            permit.wait_for_retirement();
            done_tx.send(permit).unwrap();
        });
        assert_eq!(
            wait_started_rx
                .recv_timeout(Duration::from_secs(10))
                .unwrap(),
            1,
            "uninstall must observe the reaper's unfinished child activity"
        );
        finish_tx.send(()).unwrap();
        done_rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .complete();
        join.join().unwrap();
        assert!(!owner.release_idle_worker());
        owner.retire();
        assert!(!owner.release_idle_worker());
    }

    #[test]
    fn idle_release_1308_does_nothing_for_failed_or_unstarted_owner() {
        let factory =
            FakeFactory::new([FactoryOutcome::Failure(WorkerStartFailureKind::RuntimeInit)]);
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, InlineSpawner::success());
        assert!(!owner.release_idle_worker());
        owner.configure_at_app_start(AiBackend::TensorRt);
        assert!(!owner.release_idle_worker());
        assert!(!route(&owner, anime_kind()).uses_worker());
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Failed);
        assert!(!owner.release_idle_worker());
    }

    #[test]
    fn idle_release_1308_preserves_start_retry_uninstall_and_retired_states() {
        let factory = FakeFactory::new([FactoryOutcome::Failure(
            WorkerStartFailureKind::ProcessSpawn,
        )]);
        let spawner = QueuedSpawner::new();
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory.clone(), spawner.clone());
        owner.select_backend(AiBackend::TensorRt);
        let starting = owner.snapshot();
        assert_eq!(starting.phase, TrtWorkerPhase::Starting);
        assert!(!owner.release_idle_worker());
        assert_eq!(owner.snapshot(), starting);
        spawner.run_next();
        let retry = owner.snapshot();
        assert_eq!(retry.phase, TrtWorkerPhase::Starting);
        assert_eq!(spawner.pending(), 1);
        assert!(!owner.release_idle_worker());
        assert_eq!(owner.snapshot(), retry);
        assert_eq!(spawner.pending(), 1);

        let permit = owner.begin_pack_uninstall().unwrap();
        let uninstalling = owner.snapshot();
        assert!(uninstalling.is_pack_uninstalling());
        assert!(!owner.release_idle_worker());
        assert_eq!(owner.snapshot(), uninstalling);
        spawner.run_next();
        permit.wait_for_retirement();
        permit.complete();
        assert_eq!(factory.starts.load(Ordering::Acquire), 1);
        assert_eq!(owner.ai_use_tracker().active_count_for_test(), 0);
        owner.retire();
        let retired = owner.snapshot();
        assert!(!owner.release_idle_worker());
        assert_eq!(owner.snapshot(), retired);
        assert_eq!(spawner.pending(), 0);
    }

    #[test]
    fn worker_route_generation_stays_frozen_through_same_revision_retry_and_t51() {
        let fixture = test_support::controlled_pipeline();
        fixture.owner.select_backend(AiBackend::TensorRt);
        fixture.wait_for_start();
        fixture.run_start();
        let mut old_route = route(&fixture.owner, anime_kind());
        let old_generation = old_route.generation();
        let revision = fixture.owner.snapshot().revision;

        fixture.report_worker_death();
        fixture.wait_for_start();
        assert_eq!(fixture.owner.snapshot().phase, TrtWorkerPhase::Starting);
        assert_eq!(fixture.owner.snapshot().revision, revision);
        let pending_generation = fixture.owner.route_generation(anime_kind(), None);
        assert_eq!(
            pending_generation,
            TrtRouteGeneration::DirectMl { revision }
        );
        old_route.fall_back_to_direct_ml();
        assert!(!old_route.uses_worker());
        assert_eq!(old_route.generation(), old_generation);
        assert_ne!(old_route.generation(), pending_generation);

        fixture.run_start();
        let replacement = route(&fixture.owner, anime_kind());
        assert_eq!(fixture.owner.snapshot().revision, revision);
        assert_ne!(replacement.generation(), old_generation);
        assert_eq!(old_route.generation(), old_generation);
        assert_eq!(fixture.starts.load(Ordering::Acquire), 2);
    }

    #[test]
    fn pack_uninstall_barrier_waits_for_start_task_and_route_lease_shutdown() {
        let endpoint = FakeEndpoint::healthy();
        let factory = FakeFactory::new([FactoryOutcome::Success(endpoint)]);
        let spawner = QueuedSpawner::new();
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, spawner.clone());
        owner.configure_at_app_start(AiBackend::TensorRt);
        let (_, request) = spawn_request(&owner);
        spawner.wait_for_pending(1);
        let starting_permit = owner.begin_pack_uninstall().unwrap();
        assert!(owner.snapshot().is_pack_uninstalling());
        assert!(
            !receive_route(&request).uses_worker(),
            "waiter must exit before start retirement completes"
        );

        let (start_done_tx, start_done_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            starting_permit.wait_for_retirement();
            start_done_tx.send(starting_permit).unwrap();
        });
        assert!(
            start_done_rx
                .recv_timeout(Duration::from_millis(20))
                .is_err(),
            "queued start activity must hold the uninstall barrier"
        );
        spawner.run_next();
        let starting_permit = start_done_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        starting_permit.complete();

        owner.select_backend(AiBackend::TensorRt);
        spawner.run_next();
        let route = route(&owner, anime_kind());
        assert!(route.uses_worker());
        let attached_permit = owner.begin_pack_uninstall().unwrap();
        let (route_done_tx, route_done_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            attached_permit.wait_for_retirement();
            route_done_tx.send(attached_permit).unwrap();
        });
        assert!(
            route_done_rx
                .recv_timeout(Duration::from_millis(20))
                .is_err(),
            "an in-flight request lease must hold the uninstall barrier"
        );
        drop(route);
        let attached_permit = route_done_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(attached_permit.is_current());
        attached_permit.complete();
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Disabled);
        assert!(!owner.snapshot().is_pack_uninstalling());
    }

    #[test]
    fn pack_rearm_is_deferred_until_uninstall_completes() {
        let endpoint = FakeEndpoint::healthy();
        let factory = FakeFactory::new([FactoryOutcome::Success(endpoint)]);
        let spawner = QueuedSpawner::new();
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, spawner.clone());
        owner.configure_at_app_start(AiBackend::TensorRt);

        let permit = owner.begin_pack_uninstall().unwrap();
        permit.wait_for_retirement();
        owner.pack_installed();
        owner.select_backend(AiBackend::TensorRt);
        assert!(owner.snapshot().is_pack_uninstalling());
        assert_eq!(spawner.pending(), 0);
        permit.complete();
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Eligible);
        let (_, request) = spawn_request(&owner);
        spawner.wait_for_pending(1);
        assert_request_waiting(&request);
        spawner.run_next();
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Attached);
        assert!(receive_route(&request).uses_worker());
    }

    #[test]
    fn app_retired_is_absorbing_for_every_external_rearm() {
        let factory = FakeFactory::new([]);
        let spawner = QueuedSpawner::new();
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory.clone(), spawner.clone());
        owner.configure_at_app_start(AiBackend::TensorRt);
        owner.retire();
        let retired = owner.snapshot();

        owner.select_backend(AiBackend::TensorRt);
        owner.pack_installed();
        assert!(!owner.manual_restart(retired.revision));
        assert!(owner.begin_pack_uninstall().is_none());
        assert!(!route(&owner, anime_kind()).uses_worker());
        assert_eq!(owner.snapshot(), retired);
        assert_eq!(spawner.pending(), 0);
        assert_eq!(factory.starts.load(Ordering::Acquire), 0);
    }

    #[test]
    fn models_outside_the_pack_never_start_the_worker() {
        let factory = FakeFactory::new([]);
        let owner =
            TrtWorkerLifecycleOwner::new_for_test(factory.clone(), InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);
        for kind in [
            ModelKind::InpaintMiGan,
            ModelKind::SubjectMatte,
            ModelKind::DepthDa3MonoLarge,
            ModelKind::UpscaleRealEsrGeneralV3,
            ModelKind::UpscaleNomosUni2x,
        ]
        .into_iter()
        .chain(
            crate::mangajanai_addon::MODELS
                .iter()
                .map(|entry| entry.kind),
        ) {
            assert!(!route(&owner, kind).uses_worker());
        }
        assert_eq!(factory.starts.load(Ordering::Acquire), 0);
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Eligible);
    }

    #[test]
    fn every_canonical_pack_model_enters_the_same_demand_gate() {
        for kind in TRT_WORKER_MODEL_KINDS {
            let factory =
                FakeFactory::new([FactoryOutcome::Failure(WorkerStartFailureKind::RuntimeInit)]);
            *factory.engines.lock().unwrap() = BuiltinEngineSet::for_test(Some(2));
            let owner =
                TrtWorkerLifecycleOwner::new_for_test(factory.clone(), InlineSpawner::success());
            owner.configure_at_app_start(AiBackend::TensorRt);

            assert!(!route(&owner, kind).uses_worker(), "{kind:?}");
            assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Failed, "{kind:?}");
            assert_eq!(factory.starts.load(Ordering::Acquire), 1, "{kind:?}");
        }
    }

    #[test]
    fn builtin_engine_cache_computes_outside_inner_before_lazy_start() {
        let factory = FakeFactory::new([]);
        let owner =
            TrtWorkerLifecycleOwner::new_for_test(factory.clone(), InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);
        let weak = Arc::downgrade(&owner);
        *factory.compute_hook.lock().unwrap() = Some(Arc::new(move || {
            let owner = weak.upgrade().unwrap();
            assert!(owner.inner.try_lock().is_ok());
            assert!(owner.builtin_engines.try_lock().is_ok());
            assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Eligible);
        }));
        for kind in [
            ModelKind::UpscaleRealEsrGeneralV3,
            ModelKind::UpscaleNomosUni2x,
        ] {
            assert!(!route(&owner, kind).uses_worker());
        }
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Eligible);
        assert_eq!(factory.starts.load(Ordering::Acquire), 0);
    }

    #[test]
    fn builtin_engine_cache_update_rejects_late_computation_and_preserves_state() {
        let factory = FakeFactory::new([]);
        let spawner = QueuedSpawner::new();
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory.clone(), spawner);
        owner.configure_at_app_start(AiBackend::TensorRt);
        let before = owner.snapshot();
        let backend = owner.inner.lock().unwrap().requested_backend;
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Mutex::new(release_rx);
        *factory.compute_hook.lock().unwrap() = Some(Arc::new(move || {
            entered_tx.send(()).unwrap();
            release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
        }));
        let computing = owner.clone();
        let join = std::thread::spawn(move || computing.compute_builtin_engine_set());
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        owner.pack_updated(BuiltinEngineSet::for_test(Some(2)));
        release_tx.send(()).unwrap();
        join.join().unwrap();
        assert_eq!(owner.builtin_engine_set().unwrap().usable_kinds.len(), 7);
        assert_eq!(owner.snapshot(), before);
        assert_eq!(owner.inner.lock().unwrap().requested_backend, backend);
        owner.pack_installed();
        assert!(owner.builtin_engine_set().is_none());
        owner.pack_updated(BuiltinEngineSet::for_test(Some(2)));
        let permit = owner.begin_pack_uninstall().unwrap();
        assert!(owner.builtin_engine_set().is_none());
        owner.pack_updated(BuiltinEngineSet::for_test(Some(2)));
        owner.complete_pack_uninstall(permit.revision);
        assert!(owner.builtin_engine_set().is_none());
    }

    #[test]
    fn builtin_engine_cache_waiter_rechecks_replacement_and_attached_generation() {
        let factory = FakeFactory::new([FactoryOutcome::Success(FakeEndpoint::healthy())]);
        let spawner = QueuedSpawner::new();
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, spawner.clone());
        owner.configure_at_app_start(AiBackend::TensorRt);
        let (_, request) = spawn_request(&owner);
        spawner.wait_for_pending(1);
        owner.pack_updated(BuiltinEngineSet::default());
        let direct = receive_route(&request);
        assert!(!direct.uses_worker());
        spawner.run_next();
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Attached);
        assert_eq!(
            owner.route_generation(anime_kind(), None),
            route(&owner, anime_kind()).generation()
        );
        owner.pack_updated(BuiltinEngineSet::for_test(Some(2)));
        let kind = ModelKind::UpscaleNomosUni2x;
        let worker = route(&owner, kind);
        assert!(worker.uses_worker());
        assert_eq!(owner.route_generation(kind, None), worker.generation());
        owner.pack_updated(BuiltinEngineSet::default());
        assert!(worker.uses_worker(), "an issued lease remains frozen");
        assert_eq!(
            owner.route_generation(kind, None),
            route(&owner, kind).generation()
        );
    }

    #[test]
    fn builtin_engine_cache_request_and_start_cannot_overwrite_update() {
        for via_request in [false, true] {
            let factory = FakeFactory::new([FactoryOutcome::Success(FakeEndpoint::healthy())]);
            let owner =
                TrtWorkerLifecycleOwner::new_for_test(factory.clone(), InlineSpawner::success());
            owner.configure_at_app_start(AiBackend::TensorRt);
            let weak = Arc::downgrade(&owner);
            *factory.compute_hook.lock().unwrap() = Some(Arc::new(move || {
                let owner = weak.upgrade().unwrap();
                owner.pack_updated(BuiltinEngineSet::for_test(Some(2)));
            }));
            if via_request {
                assert!(route(&owner, ModelKind::UpscaleNomosUni2x).uses_worker());
            } else {
                owner.select_backend(AiBackend::TensorRt);
            }
            assert_eq!(owner.builtin_engine_set().unwrap().usable_kinds.len(), 7);
            assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Attached);
        }
    }

    #[test]
    fn builtin_engine_cache_update_synchronizes_with_waiter_inner_lock() {
        let factory = FakeFactory::new([]);
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::TensorRt);
        owner.pack_updated(BuiltinEngineSet::for_test(None));
        let inner = owner.inner.lock().unwrap();
        let kind = ModelKind::UpscaleNomosUni2x;
        assert!(!owner.builtin_engine_set().unwrap().contains(kind));
        let updating = owner.clone();
        let (begun_tx, begun_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let join = std::thread::spawn(move || {
            begun_tx.send(()).unwrap();
            updating.pack_updated(BuiltinEngineSet::for_test(Some(2)));
            done_tx.send(()).unwrap();
        });
        begun_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        // Replacement/notification cannot pass the waiter's last predicate read.
        assert!(matches!(
            done_rx.recv_timeout(Duration::from_millis(20)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        assert!(!owner.builtin_engine_set().unwrap().contains(kind));
        let (inner, timeout) = owner
            .changed
            .wait_timeout_while(inner, Duration::from_secs(1), |_| {
                !owner.builtin_engine_set().unwrap().contains(kind)
            })
            .unwrap();
        assert!(!timeout.timed_out());
        assert!(owner.builtin_engine_set().unwrap().contains(kind));
        drop(inner);
        done_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        join.join().unwrap();
    }

    #[test]
    fn builtin_engine_cache_background_request_is_single_and_epoch_guarded() {
        let factory = FakeFactory::new([]);
        let spawner = QueuedSpawner::new();
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, spawner.clone());
        assert!(owner.builtin_engine_set().is_none());
        for _ in 0..5 {
            owner.request_builtin_engine_set();
        }
        assert_eq!(spawner.pending(), 1);
        owner.pack_updated(BuiltinEngineSet::for_test(Some(2)));
        spawner.run_next();
        assert_eq!(owner.builtin_engine_set().unwrap().usable_kinds.len(), 7);
        owner.request_builtin_engine_set();
        assert_eq!(spawner.pending(), 0);
        owner.replace_builtin_engine_set(None);
        owner.request_builtin_engine_set();
        assert_eq!(spawner.pending(), 1);
        spawner.run_next();
        assert_eq!(owner.builtin_engine_set().unwrap().usable_kinds.len(), 5);
    }

    #[test]
    fn builtin_engine_cache_read_is_io_free_and_update_preserves_disabled_backend() {
        let factory = FakeFactory::new([]);
        *factory.compute_hook.lock().unwrap() = Some(Arc::new(|| panic!("read must not compute")));
        let owner = TrtWorkerLifecycleOwner::new_for_test(factory, InlineSpawner::success());
        owner.configure_at_app_start(AiBackend::DirectMl);
        assert!(owner.builtin_engine_set().is_none());
        assert!(matches!(
            owner.route_generation(anime_kind(), None),
            TrtRouteGeneration::DirectMl { .. }
        ));
        let before = owner.snapshot();
        let backend = owner.inner.lock().unwrap().requested_backend;
        owner.pack_updated(BuiltinEngineSet::for_test(Some(2)));
        assert_eq!(owner.snapshot(), before);
        assert_eq!(owner.inner.lock().unwrap().requested_backend, backend);
    }

    #[test]
    fn product_consumers_do_not_bypass_the_lifecycle_owner() {
        let product_sources = [
            ("runtime", include_str!("runtime.rs")),
            ("app", include_str!("../app.rs")),
            ("app phases", include_str!("../app/update_phases.rs")),
            (
                "app root lifecycle",
                include_str!("../app/root_lifecycle.rs"),
            ),
            (
                "app AI terminals",
                include_str!("../app/ai_terminal_service.rs"),
            ),
            ("preferences", include_str!("../ui_dialogs/preferences.rs")),
            ("notice", include_str!("../ui_dialogs/trt_worker_notice.rs")),
            ("install", include_str!("../ui_dialogs/trt_install.rs")),
            ("remote", include_str!("../remote_ipc/container.rs")),
            ("books", include_str!("../books.rs")),
            ("materializer", include_str!("../materializer.rs")),
            ("video", include_str!("../video/upscale/job.rs")),
        ];
        for (name, source) in product_sources {
            for forbidden in [
                "TrtWorkerPool::start",
                "attach_worker_pool",
                "detach_worker_pool",
                "trt_restart_in_flight",
                "trt_auto_restart_attempts",
                "trt_spawn_restart_attempts",
            ] {
                assert!(
                    !source.contains(forbidden),
                    "{name} still bypasses lifecycle owner via {forbidden}"
                );
            }
        }
    }
}
