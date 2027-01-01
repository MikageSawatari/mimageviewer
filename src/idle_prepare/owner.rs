//! One worker and one synchronized admission/hold boundary.

use super::db::{IdlePrepareDb, ItemStamp, SkipReason};
use super::decision::{
    Decision, Failure, GpuWait, Kind, KindSet, KindState, Observation, Policy, PreparationProblem,
    Remaining, WaitReason, apply_gpu, decide,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub(crate) trait Clock: Send + Sync + 'static {
    /// A monotonic clock. Sample it outside the admission mutex.
    fn now(&self) -> Instant;

    /// Convert an already sampled time into a Condvar timeout. The fake clock
    /// can advance directly to the deadline; the real clock only does arithmetic.
    #[cfg(test)]
    fn wait_duration(&self, now: Instant, until: Instant) -> Duration {
        until.saturating_duration_since(now)
    }
}

struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// One admitted unit, including the time immediately before observing input.
#[derive(Clone)]
pub(crate) struct Admission {
    flag: Arc<AtomicBool>,
    input_checked_at: Instant,
    clock: Arc<dyn Clock>,
}
impl Admission {
    pub(crate) fn flag(&self) -> &AtomicBool {
        &self.flag
    }
    pub(crate) fn flag_arc(&self) -> Arc<AtomicBool> {
        self.flag.clone()
    }
    pub(crate) fn interrupted(&self, conditions: &dyn super::observations::Conditions) -> bool {
        if !self.flag.load(Ordering::Acquire) {
            let since_input_check = self
                .clock
                .now()
                .saturating_duration_since(self.input_checked_at);
            if conditions
                .last_input_elapsed()
                .is_some_and(|elapsed| elapsed < since_input_check)
            {
                self.flag.store(true, Ordering::Release);
            }
        }
        self.flag.load(Ordering::Acquire)
    }
    /// Wait for low-priority IO before touching the source. Once acquired,
    /// check again even when the semaphore never needed to wait.
    pub(super) fn acquire_low_io(
        &self,
        io: &crate::io_semaphore::GlobalIoSemaphore,
        interrupted: impl Fn() -> bool,
    ) -> Option<crate::io_semaphore::IoPermit> {
        let permit = io.acquire_cancellable_until(
            crate::io_semaphore::IoPriority::Low,
            self.flag(),
            || {
                if interrupted() {
                    Duration::ZERO
                } else {
                    Duration::MAX
                }
            },
        )?;
        (!interrupted()).then_some(permit)
    }

    #[cfg(test)]
    pub(crate) fn for_test() -> Self {
        Self {
            flag: Arc::new(AtomicBool::new(false)),
            input_checked_at: Instant::now(),
            clock: Arc::new(SystemClock),
        }
    }
}

#[derive(Debug)]
pub(crate) enum Search<C> {
    More,
    Found(C),
    Exhausted,
    /// No available work remains, but a source drive needs another check.
    MissingDrive(PathBuf),
}

#[derive(Debug)]
pub(crate) enum CreateOutcome {
    Created,
    AlreadyExists,
    Unreadable(ItemStamp),
    Cancelled,
    ModelMissing,
    Interrupted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Preparation {
    Ready,
    Unavailable(PreparationProblem),
    Interrupted,
}

/// Owned by the worker. The implementation keeps its review cursor in memory.
/// All methods run outside the admission mutex.
/// Catalog handles/leases are bounded to a unit. An execution resource may
/// survive units only while has_resources reports it; the owner releases it
/// before going quiet or switching kinds.
pub(crate) trait Work: Send + 'static {
    type Candidate;

    /// A retained execution resource prevents quiet until release returns.
    fn has_resources(&self) -> bool {
        false
    }

    /// Relinquish ownership before any operation that can fail or panic.
    fn release_resources(&mut self) -> Result<(), Failure> {
        Ok(())
    }

    /// Return the newly observed waits, or preserve the previous waits for
    /// other kinds when the selected kind bypasses the sample.
    fn gpu_condition(
        &mut self,
        _now: Instant,
        _kind: Kind,
        _retained: Option<Kind>,
        _active: KindSet,
        _previous: &GpuWait,
    ) -> GpuWait {
        GpuWait::default()
    }

    fn interrupt_gpu(&mut self) {}

    /// Pending inventory recounts must finish even if creation is unavailable.
    /// This queries worker-owned memory only.
    fn has_uncounted_changes(&self, _kind: Kind) -> bool {
        false
    }

    /// Pure cached preparation result; None requires an admitted preparation unit.
    fn preparation(&self, _kind: Kind) -> Option<Preparation> {
        Some(Preparation::Ready)
    }
    fn prepare(&mut self, _kind: Kind, _cancel: &Admission) -> Result<Preparation, Failure> {
        Ok(Preparation::Ready)
    }

    fn load_bookkeeping(&mut self, _db: &IdlePrepareDb) -> Result<(), Failure> {
        Ok(())
    }

    fn update_skipped_count(&mut self, _db: &IdlePrepareDb) -> Result<(), Failure> {
        Ok(())
    }

    /// Read only scheduling observations (no candidate/storage work). Called
    /// again after a deadline/notification and before admitting each unit.
    fn observe(&mut self, policy: &Policy, now: Instant) -> Observation;

    /// Bounded bookkeeping only; inventory traversal belongs to find_step.
    fn reset_plan(&mut self, kinds: KindSet, db: &mut IdlePrepareDb) -> Result<(), Failure>;

    /// Drop any cached "not created" checks and unconsumed candidate while
    /// retaining the review position. Re-read the current chunk on resumption.
    fn discard_checks(&mut self);
    fn forget_models(&mut self, _kinds: KindSet) {}

    /// Inspect ONE bounded chunk (e.g. a catalog or a bounded DB page), then
    /// return. Never loop over the whole inventory here. Returning Found must
    /// retain the position of that candidate until create consumes it; a hold
    /// or plan reset may prevent create from being called at all. A returned
    /// candidate must be data only (no storage or other active resource lease).
    fn find_step(
        &mut self,
        kind: Kind,
        db: &mut IdlePrepareDb,
    ) -> Result<Search<Self::Candidate>, Failure>;

    /// Consume one admitted candidate. Use with_read_marker immediately around
    /// the actual image read, after the final signature and admission checks.
    /// Return Cancelled for normal cancellation; fatal errors stop the kind.
    /// A cancellation must either have a corresponding scheduling/invalidation
    /// event, or let the next search step advance past the obsolete candidate.
    fn create(
        &mut self,
        kind: Kind,
        candidate: Self::Candidate,
        cancel: &Admission,
        db: &mut IdlePrepareDb,
    ) -> Result<CreateOutcome, Failure>;
}

/// The latest status is overwritten in place. No status queue or repaint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    NotStarted,
    Ready,
    Waiting {
        reason: WaitReason,
        until: Option<Instant>,
    },
    Running(Kind),
    Stopping(Kind),
    Stopped,
}

impl Status {
    fn is_quiet(&self) -> bool {
        !matches!(self, Self::Running(_) | Self::Stopping(_))
    }
}

// Independent notifications accumulate until the next admitted search.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct PlanChange {
    reviews: KindSet,
    settings: KindSet,
    models: KindSet,
    arrived: bool,
    recheck: bool,
    retry: bool,
}
impl PlanChange {
    const NONE: Self = Self {
        reviews: KindSet::empty(),
        settings: KindSet::empty(),
        models: KindSet::empty(),
        arrived: false,
        recheck: false,
        retry: false,
    };
    const ARRIVED: Self = Self {
        arrived: true,
        ..Self::NONE
    };
    const RECHECK: Self = Self {
        recheck: true,
        ..Self::NONE
    };
    const RESET: Self = Self::review(KindSet::all());
    const RETRY_SKIPPED: Self = Self {
        retry: true,
        ..Self::RESET
    };
    const fn review(kinds: KindSet) -> Self {
        Self {
            reviews: kinds,
            ..Self::NONE
        }
    }
    const fn settings(kinds: KindSet) -> Self {
        Self {
            settings: kinds,
            ..Self::review(kinds)
        }
    }
    const fn model_change(kinds: KindSet) -> Self {
        Self {
            models: kinds,
            ..Self::review(kinds)
        }
    }
    fn merge(self, other: Self) -> Self {
        Self {
            reviews: self.reviews.union(other.reviews),
            settings: self.settings.union(other.settings),
            models: self.models.union(other.models),
            arrived: self.arrived || other.arrived,
            recheck: self.recheck || other.recheck,
            retry: self.retry || other.retry,
        }
    }
    fn is_empty(self) -> bool {
        self == Self::NONE
    }
    fn discards_checks(self) -> bool {
        self.recheck || !self.reviews.is_empty()
    }
    fn requires_bookkeeping(self) -> bool {
        self.retry || !self.settings.is_empty()
    }
    fn inventory_only(self) -> bool {
        self.arrived && !self.discards_checks()
    }
}

type Wake = Box<dyn FnOnce() + Send + 'static>;

/// Read the existing playback and terminal flags, without retaining the player.
pub(crate) struct PlaybackSource {
    clock: std::sync::Weak<crate::video::clock::AvClock>,
    cancel: std::sync::Weak<AtomicBool>,
}
impl PlaybackSource {
    pub(crate) fn new(clock: &Arc<crate::video::clock::AvClock>, cancel: &Arc<AtomicBool>) -> Self {
        Self {
            clock: Arc::downgrade(clock),
            cancel: Arc::downgrade(cancel),
        }
    }
    fn is_active(&self) -> bool {
        self.cancel
            .upgrade()
            .is_some_and(|cancel| !cancel.load(Ordering::Acquire))
            && self.clock.upgrade().is_some_and(|clock| clock.is_playing())
    }
    fn same_player(&self, other: &Self) -> bool {
        self.clock.ptr_eq(&other.clock) && self.cancel.ptr_eq(&other.cancel)
    }
}

struct State {
    policy: Policy,
    kinds: Vec<KindState>,
    status: Status,
    pending: PlanChange,
    cancel: Option<Arc<AtomicBool>>,
    holds: BTreeMap<u64, Option<Wake>>,
    next_hold: u64,
    revision: u64,
    activities: BTreeMap<u64, super::decision::AppReason>,
    next_activity: u64,
    playback: Vec<PlaybackSource>,
}

impl State {
    fn interrupt(&self) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Release);
        }
    }
    fn queue(&mut self, change: PlanChange) {
        if change.discards_checks() {
            self.interrupt();
        }
        self.pending = self.pending.merge(change);
    }

    fn decision(&self, now: Instant, observed: &Observation, preferred: Option<Kind>) -> Decision {
        let mut policy = self.policy.clone();
        policy.app_reasons.extend(self.activities.values().copied());
        if self.playback.iter().any(PlaybackSource::is_active) {
            policy
                .app_reasons
                .insert(super::decision::AppReason::Playback);
        }
        decide(
            now,
            &policy,
            &self.kinds,
            !self.holds.is_empty(),
            observed,
            preferred,
        )
    }

    fn runnable_kinds(&self) -> KindSet {
        self.kinds
            .iter()
            .filter(|kind| kind.has_target && kind.remaining == Remaining::Yes)
            .fold(KindSet::empty(), |set, kind| {
                set.union(KindSet::one(kind.kind))
            })
    }

    fn needs_conditions(&self) -> bool {
        self.policy.enabled
            && self.kinds.iter().any(|kind| {
                kind.has_target
                    && matches!(kind.remaining, Remaining::Yes | Remaining::MissingDrive(_))
            })
    }

    fn targets_changed(&self, targets: &[Kind]) -> bool {
        self.kinds
            .iter()
            .any(|kind| kind.has_target != targets.contains(&kind.kind))
    }

    fn set_targets(&mut self, targets: &[Kind]) {
        for kind in &mut self.kinds {
            kind.has_target = targets.contains(&kind.kind);
        }
    }

    fn apply_policy(&mut self, policy: Policy, targets: &[Kind]) -> bool {
        let reset = self.targets_changed(targets);
        if !reset && self.policy == policy {
            return false;
        }
        let enabled_changed = self.policy.enabled != policy.enabled;
        if reset
            || enabled_changed
            || self.policy.allow_in_tray != policy.allow_in_tray
            || self.policy.allow_battery != policy.allow_battery
            || self.policy.wait_for_gpu != policy.wait_for_gpu
            || (policy.in_tray && !policy.allow_in_tray)
            || !policy.app_reasons.is_empty()
        {
            self.interrupt();
        }
        if reset {
            self.request_settings(targets, &[]);
        }
        self.set_targets(targets);
        self.policy = policy;
        self.revision += 1;
        reset || enabled_changed || self.needs_conditions()
    }

    fn request_review(&mut self, kinds: KindSet) {
        self.queue_review(PlanChange::review(kinds));
    }
    fn queue_review(&mut self, change: PlanChange) {
        self.queue(change);
        for kind in &mut self.kinds {
            if change.reviews.contains(kind.kind) && !matches!(kind.remaining, Remaining::Failed(_))
            {
                kind.remaining = Remaining::Yes;
            }
        }
    }
    fn request_settings(&mut self, targets: &[Kind], changed: &[Kind]) {
        let kinds = self
            .kinds
            .iter()
            .filter(|kind| {
                changed.contains(&kind.kind) || kind.has_target != targets.contains(&kind.kind)
            })
            .fold(KindSet::empty(), |set, kind| {
                set.union(KindSet::one(kind.kind))
            });
        self.queue_review(PlanChange::settings(kinds));
    }

    fn can_bookkeep(&self) -> bool {
        self.kinds
            .iter()
            .any(|kind| !matches!(kind.remaining, Remaining::Failed(_)))
    }

    fn fail_all(&mut self, failure: Failure) {
        for item in &mut self.kinds {
            item.remaining = Remaining::Failed(failure.clone());
        }
    }

    fn remaining(&mut self, kind: Kind) -> &mut Remaining {
        &mut self
            .kinds
            .iter_mut()
            .find(|item| item.kind == kind)
            .unwrap()
            .remaining
    }

    fn take_quiet_waiters(&mut self) -> Vec<Wake> {
        debug_assert!(self.status.is_quiet());
        self.holds.values_mut().filter_map(Option::take).collect()
    }
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    clock: Arc<dyn Clock>,
    stopping: Arc<AtomicBool>,
}

impl Shared {
    fn stop(&self) {
        self.stopping.store(true, Ordering::Release);
        let mut state = self.state.lock().unwrap();
        state.interrupt();
        state.status = match state.status {
            Status::Running(kind) | Status::Stopping(kind) => Status::Stopping(kind),
            _ => Status::Stopped,
        };
        self.changed.notify_all();
    }
}

pub(crate) struct IdlePrepareOwner {
    shared: Arc<Shared>,
}

impl IdlePrepareOwner {
    pub(crate) fn new(policy: Policy, targets: &[Kind]) -> Self {
        Self::with_clock(policy, targets, Arc::new(SystemClock))
    }

    pub(crate) fn with_clock(policy: Policy, targets: &[Kind], clock: Arc<dyn Clock>) -> Self {
        Self {
            shared: Arc::new(Shared {
                state: Mutex::new(State {
                    policy,
                    kinds: Kind::PRIORITY
                        .iter()
                        .map(|&kind| KindState {
                            kind,
                            has_target: targets.contains(&kind),
                            remaining: Remaining::Yes,
                        })
                        .collect(),
                    status: Status::NotStarted,
                    pending: PlanChange::RESET,
                    cancel: None,
                    holds: BTreeMap::new(),
                    next_hold: 0,
                    revision: 0,
                    activities: BTreeMap::new(),
                    next_activity: 0,
                    playback: Vec::new(),
                }),
                changed: Condvar::new(),
                clock,
                stopping: Arc::new(AtomicBool::new(false)),
            }),
        }
    }

    /// Start at most once; the DB is opened on the worker, at first admission.
    pub(crate) fn start(&self, work: impl Work, data_dir: PathBuf) -> std::io::Result<()> {
        {
            let mut state = self.shared.state.lock().unwrap();
            if state.status != Status::NotStarted {
                return Err(std::io::Error::other(
                    "idle preparation already started or stopped",
                ));
            }
            state.status = Status::Ready;
        }
        let shared = self.shared.clone();
        #[cfg(test)]
        let test_epochs = crate::page_edit_write_epoch::TestEpochScope::capture();
        let result = std::thread::Builder::new()
            .name("idle-prepare".into())
            .spawn(move || {
                #[cfg(test)]
                let _epoch_scope = test_epochs.map_or_else(
                    crate::page_edit_write_epoch::TestEpochScope::fresh,
                    crate::page_edit_write_epoch::TestEpochScope::enter,
                );
                lower_thread_priority();
                worker(&shared, work, data_dir);
            });
        if let Err(error) = result {
            crate::log!("idle_prepare: worker start failed: {error}");
            let mut state = self.shared.state.lock().unwrap();
            state.status = Status::Stopped;
            return Err(error);
        }
        // Dropping the handle detaches. App shutdown never joins this worker.
        Ok(())
    }

    /// Publish App-side blockers and reset the review of each changed kind.
    pub(crate) fn set_policy(&self, policy: Policy, targets: &[Kind]) {
        let mut state = self.shared.state.lock().unwrap();
        if state.apply_policy(policy, targets) {
            self.shared.changed.notify_all();
        }
    }

    pub(crate) fn policy(&self) -> Policy {
        self.shared.state.lock().unwrap().policy.clone()
    }

    /// The snapshot is memory-only. Publish it at the same admission boundary
    /// as the policy and optional review invalidation, including observation-only settings.
    pub(crate) fn update_settings(
        &self,
        policy: Policy,
        targets: &[Kind],
        changed: &[Kind],
        publish: impl FnOnce(),
    ) {
        let mut state = self.shared.state.lock().unwrap();
        publish();
        state.interrupt();
        state.request_settings(targets, changed);
        state.set_targets(targets);
        state.policy = policy;
        state.revision += 1;
        self.shared.changed.notify_all();
    }

    /// Publish every window's playback sources and projected blockers at one
    /// admission boundary, so switching between two reasons cannot admit work.
    pub(crate) fn publish_app_conditions(
        &self,
        policy: Policy,
        targets: &[Kind],
        clocks: Vec<PlaybackSource>,
    ) {
        let mut state = self.shared.state.lock().unwrap();
        let playback_changed = clocks.len() != state.playback.len()
            || !clocks
                .iter()
                .zip(&state.playback)
                .all(|(a, b)| a.same_player(b));
        if playback_changed {
            for source in &clocks {
                if let Some(clock) = source.clock.upgrade() {
                    clock.set_idle_prepare_waker(self.condition_waker());
                }
            }
            state.playback = clocks;
            if state.playback.iter().any(PlaybackSource::is_active) {
                state.interrupt();
            }
            state.revision += 1;
        }
        let wake = state.apply_policy(policy, targets);
        if wake || (playback_changed && state.needs_conditions()) {
            self.shared.changed.notify_all();
        }
    }

    pub(crate) fn condition_waker(&self) -> Arc<dyn Fn() + Send + Sync> {
        let weak = Arc::downgrade(&self.shared);
        Arc::new(move || {
            if let Some(shared) = weak.upgrade() {
                let mut state = shared.state.lock().unwrap();
                if state.playback.iter().any(PlaybackSource::is_active) {
                    state.interrupt();
                }
                state.revision += 1;
                if state.needs_conditions() {
                    shared.changed.notify_all();
                }
            }
        })
    }

    pub(crate) fn stopping_flag(&self) -> Arc<AtomicBool> {
        self.shared.stopping.clone()
    }

    pub(crate) fn activity_source(&self) -> IdleActivitySource {
        IdleActivitySource(Arc::downgrade(&self.shared))
    }
    pub(crate) fn activity(&self, reason: super::decision::AppReason) -> IdleActivity {
        self.activity_source().begin(reason).expect("owner exists")
    }

    /// Full review requested by tests. A fatal error remains latched.
    #[cfg(test)]
    pub(crate) fn invalidate_plan(&self) {
        let mut state = self.shared.state.lock().unwrap();
        state.request_review(KindSet::all());
        self.shared.changed.notify_all();
    }

    #[cfg(test)]
    pub(crate) fn model_changed(&self, kinds: KindSet) {
        let mut state = self.shared.state.lock().unwrap();
        state.queue_review(PlanChange::model_change(kinds));
        self.shared.changed.notify_all();
    }
    pub(crate) fn invalidate_kinds(&self, kinds: KindSet) {
        let mut state = self.shared.state.lock().unwrap();
        state.request_review(kinds);
        self.shared.changed.notify_all();
    }

    /// B3 connects this one wake to InventoryChanges. Weak ownership avoids
    /// keeping a stopped owner alive through the inventory subscription.
    pub(crate) fn inventory_waker(&self) -> Arc<dyn Fn() + Send + Sync> {
        let shared = Arc::downgrade(&self.shared);
        Arc::new(move || {
            let Some(shared) = shared.upgrade() else {
                return;
            };
            let mut state = shared.state.lock().unwrap();
            state.queue(PlanChange::ARRIVED);
            for kind in &mut state.kinds {
                if !matches!(kind.remaining, Remaining::Failed(_)) {
                    kind.remaining = Remaining::Yes;
                }
            }
            if state.can_bookkeep() {
                shared.changed.notify_all();
            }
        })
    }

    pub(crate) fn retry_skipped(&self) {
        let mut state = self.shared.state.lock().unwrap();
        state.queue_review(PlanChange::RETRY_SKIPPED);
        self.shared.changed.notify_all();
    }

    #[cfg(test)]
    pub(crate) fn activity_count_for_test(&self, reason: super::decision::AppReason) -> usize {
        self.shared
            .state
            .lock()
            .unwrap()
            .activities
            .values()
            .filter(|&&active| active == reason)
            .count()
    }

    #[cfg(test)]
    pub(crate) fn hold_count_for_test(&self) -> usize {
        self.shared.state.lock().unwrap().holds.len()
    }
    #[cfg(test)]
    pub(crate) fn wait_for_hold_waiter_for_test(&self) {
        let state = self.shared.state.lock().unwrap();
        let (state, _) = self
            .shared
            .changed
            .wait_timeout_while(state, Duration::from_secs(10), |state| {
                !state.holds.values().any(Option::is_some)
            })
            .unwrap();
        assert!(state.holds.values().any(Option::is_some));
    }

    #[cfg(test)]
    pub(crate) fn wait_for_hold_count_for_test(&self, count: usize) {
        let state = self.shared.state.lock().unwrap();
        let (state, _) = self
            .shared
            .changed
            .wait_timeout_while(state, Duration::from_secs(10), |state| {
                state.holds.len() != count
            })
            .unwrap();
        assert_eq!(state.holds.len(), count);
    }

    #[cfg(test)]
    pub(crate) fn auto_tag_reset_pending_for_test(&self) -> bool {
        self.review_pending_for_test(KindSet::one(Kind::AutoTag))
    }

    #[cfg(test)]
    pub(crate) fn review_pending_for_test(&self, kinds: KindSet) -> bool {
        self.shared.state.lock().unwrap().pending.reviews == kinds
    }

    #[cfg(test)]
    pub(crate) fn reset_pending_for_test(&self) -> bool {
        self.shared.state.lock().unwrap().pending.reviews == KindSet::all()
    }

    #[cfg(test)]
    pub(crate) fn wait_for_status_for_test(&self, predicate: impl Fn(&Status) -> bool) {
        let state = self.shared.state.lock().unwrap();
        let (state, _) = self
            .shared
            .changed
            .wait_timeout_while(state, Duration::from_secs(10), |state| {
                !predicate(&state.status)
            })
            .unwrap();
        assert!(
            predicate(&state.status),
            "unexpected status: {:?}",
            state.status
        );
    }

    pub(crate) fn status(&self) -> Status {
        self.shared.state.lock().unwrap().status.clone()
    }

    pub(crate) fn status_and_kinds(&self) -> (Status, Vec<KindState>) {
        let state = self.shared.state.lock().unwrap();
        (state.status.clone(), state.kinds.clone())
    }

    pub(crate) fn hold(&self) -> IdleHold {
        Self::take_hold(&self.shared)
    }

    /// Acquire at the worker's publication boundary without stopping idle work during download.
    pub(crate) fn delayed_hold(&self) -> impl FnOnce() -> IdleHold + Send + 'static {
        let shared = self.shared.clone();
        move || Self::take_hold(&shared)
    }

    fn take_hold(shared: &Arc<Shared>) -> IdleHold {
        let mut state = shared.state.lock().unwrap();
        let id = state.next_hold;
        state.next_hold += 1;
        state.holds.insert(id, None);
        state.interrupt();
        // Interrupt a condition deadline, but do not wake an exhausted worker.
        if state.needs_conditions() {
            shared.changed.notify_all();
        }
        IdleHold {
            shared: shared.clone(),
            id,
        }
    }

    pub(crate) fn stop(&self) {
        self.shared.stop();
    }
}

#[derive(Clone)]
pub(crate) struct IdleActivitySource(std::sync::Weak<Shared>);
impl IdleActivitySource {
    pub(crate) fn begin(&self, reason: super::decision::AppReason) -> Option<IdleActivity> {
        let shared = self.0.upgrade()?;
        let mut state = shared.state.lock().unwrap();
        let id = state.next_activity;
        state.next_activity += 1;
        state.activities.insert(id, reason);
        state.interrupt();
        state.revision += 1;
        if state.needs_conditions() {
            shared.changed.notify_all();
        }
        Some(IdleActivity {
            shared: self.0.clone(),
            id,
        })
    }
}
pub(crate) struct IdleActivity {
    shared: std::sync::Weak<Shared>,
    id: u64,
}
impl IdleActivity {
    /// The settings-family worker may require process exit before the UI has
    /// harvested its result. Retire the old settings' preparation immediately.
    pub(crate) fn stop_owner(&self) {
        if let Some(shared) = self.shared.upgrade() {
            shared.stop();
        }
    }
}
impl Drop for IdleActivity {
    fn drop(&mut self) {
        if let Some(shared) = self.shared.upgrade() {
            let mut state = shared.state.lock().unwrap();
            state.activities.remove(&self.id);
            state.revision += 1;
            if state.needs_conditions() {
                shared.changed.notify_all();
            }
        }
    }
}

impl Drop for IdlePrepareOwner {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct IdleHold {
    shared: Arc<Shared>,
    id: u64,
}

impl std::fmt::Debug for IdleHold {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdleHold").field("id", &self.id).finish()
    }
}

impl IdleHold {
    /// Worker-only wait. Cancellation is checked before and after the running unit.
    pub(crate) fn wait_until_quiet(&self, cancelled: impl Fn() -> bool) -> bool {
        self.wait_until_quiet_or_cancel(cancelled, &crossbeam_channel::never())
    }

    /// The import owner joins its worker on exit. It can cancel the wait by
    /// disconnecting this channel before joining, without waiting for idle work.
    pub(crate) fn wait_until_quiet_or_cancel(
        &self,
        cancelled: impl Fn() -> bool,
        cancel_wake: &crossbeam_channel::Receiver<()>,
    ) -> bool {
        if cancelled() {
            return false;
        }
        if !self.is_quiet() {
            let (tx, rx) = crossbeam_channel::bounded(1);
            self.notify_when_quiet(move || {
                let _ = tx.send(());
            });
            crossbeam_channel::select! {
                recv(rx) -> result => if result.is_err() { return false; },
                recv(cancel_wake) -> _ => return false,
            }
        }
        !cancelled()
    }

    pub(crate) fn invalidate_plan(&self) {
        let mut state = self.shared.state.lock().unwrap();
        state.request_review(KindSet::all());
        self.shared.changed.notify_all();
    }
    pub(crate) fn model_changed(&self, kinds: KindSet) {
        let mut state = self.shared.state.lock().unwrap();
        state.queue_review(PlanChange::model_change(kinds));
        self.shared.changed.notify_all();
    }
    pub(crate) fn invalidate_kinds(&self, kinds: KindSet) {
        let mut state = self.shared.state.lock().unwrap();
        state.request_review(kinds);
        self.shared.changed.notify_all();
    }
    pub(crate) fn is_quiet(&self) -> bool {
        self.shared.state.lock().unwrap().status.is_quiet()
    }

    /// One-shot registration per hold. If already quiet, invoke immediately.
    /// A new registration replaces the previous pending registration.
    pub(crate) fn notify_when_quiet(&self, wake: impl FnOnce() + Send + 'static) {
        let mut state = self.shared.state.lock().unwrap();
        if state.status.is_quiet() {
            drop(state);
            wake();
        } else {
            let old = state
                .holds
                .get_mut(&self.id)
                .unwrap()
                .replace(Box::new(wake));
            #[cfg(test)]
            self.shared.changed.notify_all();
            drop(state);
            drop(old);
        }
    }
}

impl Drop for IdleHold {
    fn drop(&mut self) {
        let mut state = self.shared.state.lock().unwrap();
        let waiter = state.holds.remove(&self.id);
        if state.holds.is_empty() {
            state.queue(PlanChange::RECHECK);
            if state.needs_conditions()
                || (state.pending.requires_bookkeeping() && state.can_bookkeep())
            {
                self.shared.changed.notify_all();
            }
        }
        #[cfg(test)]
        self.shared.changed.notify_all();
        // A callback can capture a resource whose destructor re-enters us.
        drop(state);
        drop(waiter);
    }
}

enum Step<C> {
    Bookkeeping(PlanChange),
    Search(PlanChange),
    Create(C),
    Prepare,
    Release,
}

fn apply_plan_change(
    work: &mut impl Work,
    db: &mut IdlePrepareDb,
    change: PlanChange,
) -> Result<(), Failure> {
    if change.retry {
        db.retry_skipped()?;
        work.update_skipped_count(db)?;
    }
    // A reset of every kind already discards every check.
    if change.discards_checks() && change.reviews != KindSet::all() {
        work.discard_checks();
    }
    if !change.models.is_empty() {
        work.forget_models(change.models);
    }
    if !change.reviews.is_empty() {
        work.reset_plan(change.reviews, db)?;
    }
    Ok(())
}

fn worker<W: Work>(shared: &Shared, mut work: W, data_dir: PathBuf) {
    crate::log!("idle_prepare: worker started");
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        worker_loop(shared, &mut work, data_dir);
    }))
    .is_err();
    // Resource ownership must end before the final quiet publication, even if
    // observation or GPU sampling panicked between admitted units.
    let cleanup_failed =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(work))).is_err();
    if failed || cleanup_failed {
        crate::log!("idle_prepare: worker stopped after panic");
    }
    shared.stopping.store(true, Ordering::Release);
    let mut state = shared
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if failed || cleanup_failed {
        state.fail_all(Failure::Work("idle preparation worker panicked".into()));
    }
    state.cancel = None;
    state.status = Status::Stopped;
    shared.state.clear_poison();
    let waiters = state.take_quiet_waiters();
    shared.changed.notify_all();
    drop(state);
    for wake in waiters {
        wake();
    }
    crate::log!("idle_prepare: worker ended");
}

fn worker_loop<W: Work>(shared: &Shared, work: &mut W, data_dir: PathBuf) {
    let initialization = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let db = IdlePrepareDb::open(&data_dir)?;
        work.load_bookkeeping(&db)?;
        Ok(db)
    }))
    .unwrap_or_else(|_| Err(Failure::Work("bookkeeping panicked".into())));
    let mut db = match initialization {
        Ok(db) => Some(db),
        Err(error) => {
            crate::log!("idle_prepare: bookkeeping unavailable: {error:?}");
            shared.state.lock().unwrap().fail_all(error);
            None
        }
    };
    let mut candidates = BTreeMap::<Kind, W::Candidate>::new();
    let mut current = None;
    let mut created = 0;
    let mut retained: Option<Kind> = None;
    let mut last_reason = None;
    let mut gpu_active = false;
    let mut gpu_wait = GpuWait::default();
    loop {
        let (policy, revision, runnable) = {
            let state = shared.state.lock().unwrap();
            if matches!(state.status, Status::Stopped | Status::Stopping(_)) {
                break;
            }
            (state.policy.clone(), state.revision, state.runnable_kinds())
        };
        // Candidates contain data only; drop obsolete ones outside the mutex.
        candidates.retain(|kind, _| runnable.contains(*kind));
        let input_checked_at = shared.clock.now();
        let observed = work.observe(&policy, input_checked_at);
        let preparations: BTreeMap<_, _> = candidates
            .keys()
            .map(|&kind| (kind, work.preparation(kind)))
            .collect();
        let uncounted = preparations
            .iter()
            .filter(|(kind, preparation)| {
                matches!(preparation, Some(Preparation::Unavailable(_)))
                    && work.has_uncounted_changes(**kind)
            })
            .fold(KindSet::empty(), |set, (&kind, _)| {
                set.union(KindSet::one(kind))
            });
        let ready = preparations
            .iter()
            .filter(|(_, preparation)| **preparation == Some(Preparation::Ready))
            .fold(KindSet::empty(), |set, (&kind, _)| {
                set.union(KindSet::one(kind))
            });
        let mut now = shared.clock.now();
        let mut state = shared.state.lock().unwrap();
        if matches!(state.status, Status::Stopped | Status::Stopping(_)) {
            break;
        }
        if state.revision != revision {
            continue;
        }
        let preferred = current.filter(|_| created < 512);
        let base = state.decision(now, &observed, preferred);
        if matches!(base, Decision::Run(_)) && state.pending.is_empty() {
            let mut unavailable = false;
            for (&kind, preparation) in &preparations {
                if let Some(Preparation::Unavailable(reason)) = preparation {
                    if uncounted.contains(kind) {
                        // Found retains its review position. Search can recount
                        // the next batch and offer the same candidate again.
                        candidates.remove(&kind);
                    } else {
                        *state.remaining(kind) = Remaining::Unavailable(*reason);
                    }
                    unavailable = true;
                }
            }
            if unavailable {
                continue;
            }
        }
        let base = state.decision(now, &observed, preferred);
        // Only prepared candidates and retained models require GPU permission.
        // A notice supersedes all candidates, while a retained model still
        // needs monitoring until it is released.
        let gated_kinds = |state: &State| {
            let mut gated = if state.pending.is_empty() {
                ready
            } else {
                KindSet::empty()
            };
            if let Some(kind) =
                retained.filter(|kind| !state.pending.discards_checks() && kind.is_ai())
            {
                gated = gated.union(KindSet::one(kind));
            }
            state
                .runnable_kinds()
                .iter()
                .filter(|kind| kind.is_ai() && gated.contains(*kind))
                .fold(KindSet::empty(), |set, kind| set.union(KindSet::one(kind)))
        };
        let gated = gated_kinds(&state);
        let mut decision = if policy.wait_for_gpu {
            apply_gpu(base.clone(), &state.kinds, &gpu_wait.active(now), gated)
        } else {
            base.clone()
        };
        let check_kind = match decision {
            Decision::Run(kind) if policy.wait_for_gpu && gated.contains(kind) => Some(kind),
            _ => None,
        };
        // Thumbnail and database-only units preserve the shared low samples.
        let interrupts_gpu = |decision: &Decision, pending: PlanChange| {
            matches!(decision, Decision::Wait { .. }) || pending.discards_checks()
        };
        let interrupt_gpu = gpu_active && interrupts_gpu(&base, state.pending);
        if check_kind.is_some() || interrupt_gpu {
            drop(state);
            if let Some(kind) = check_kind {
                gpu_wait = work.gpu_condition(
                    now,
                    kind,
                    retained.filter(|kind| kind.is_ai()),
                    gated,
                    &gpu_wait,
                );
                gpu_active = true;
            } else {
                work.interrupt_gpu();
                gpu_active = false;
                gpu_wait = GpuWait::default();
            }
            now = shared.clock.now();
            state = shared.state.lock().unwrap();
            if matches!(state.status, Status::Stopped | Status::Stopping(_)) {
                break;
            }
            if state.revision != revision {
                continue;
            }
            let fresh = state.decision(now, &observed, preferred);
            if gpu_active && interrupts_gpu(&fresh, state.pending) {
                drop(state);
                work.interrupt_gpu();
                gpu_active = false;
                gpu_wait = GpuWait::default();
                continue;
            }
            if fresh != base || gated_kinds(&state) != gated {
                continue;
            }
            if check_kind.is_some() {
                // Select again from the ordinary priority decision using the new sample.
                decision = apply_gpu(fresh, &state.kinds, &gpu_wait, gated);
            } else {
                decision = fresh;
            }
        }
        // A committed settings change invalidates persisted counts even while
        // the feature is disabled or waiting for conditions. Explicit Retry
        // also edits only idle_prepare.db. Neither operation inspects images.
        let bookkeeping = matches!(decision, Decision::Wait { .. })
            && state.pending.requires_bookkeeping()
            && state.holds.is_empty()
            && state.can_bookkeep();
        if matches!(decision, Decision::Wait { .. })
            || matches!(decision, Decision::Run(next) if current != Some(next) || created >= 512)
        {
            current = None;
            created = 0;
        }
        let release = retained.is_some_and(|kind| {
            !matches!(decision, Decision::Run(next) if next == kind)
                || state.pending.discards_checks()
        });
        let kind = match decision {
            _ if release => retained.unwrap(),
            Decision::Run(kind) => kind,
            Decision::Wait { .. } if bookkeeping => Kind::PRIORITY[0],
            Decision::Wait { reason, until } => {
                if last_reason.as_ref() != Some(&reason) {
                    last_reason = Some(reason.clone());
                    drop(state);
                    crate::log!(
                        "idle_prepare: waiting {} {} path={:?}",
                        reason.log_word(),
                        reason.log_detail(),
                        reason.log_path()
                    );
                    continue;
                }
                state.status = Status::Waiting {
                    reason: reason.clone(),
                    until,
                };
                #[cfg(test)]
                shared.changed.notify_all();
                if let Some(deadline) = until {
                    #[cfg(not(test))]
                    let duration = deadline.saturating_duration_since(now);
                    #[cfg(test)]
                    let duration = shared.clock.wait_duration(now, deadline);
                    let (mut state, timeout) =
                        shared.changed.wait_timeout(state, duration).unwrap();
                    // Source drives also become eligible after an AI-only
                    // 60-second GPU wait. A 5-second warm-up is not a drive poll.
                    if timeout.timed_out()
                        && matches!(
                            reason,
                            WaitReason::SourceDriveMissing { .. }
                                | WaitReason::GpuBusy
                                | WaitReason::GpuMemory
                                | WaitReason::GpuUnavailable
                        )
                    {
                        for kind in &mut state.kinds {
                            if matches!(kind.remaining, Remaining::MissingDrive(_)) {
                                kind.remaining = Remaining::Yes;
                            }
                        }
                    }
                } else {
                    drop(shared.changed.wait(state).unwrap());
                }
                continue;
            }
        };
        let resumed = last_reason.take().is_some();
        // The same critical section owns both the decision and the permit.
        // Searching and creating are distinct permits, so a hold between them
        // prevents the create even if the search found an unconsumed candidate.
        let step = if release {
            Step::Release
        } else {
            if current != Some(kind) || created >= 512 {
                current = Some(kind);
                created = 0;
            }
            let change = std::mem::take(&mut state.pending);
            if bookkeeping {
                Step::Bookkeeping(change)
            } else if change.is_empty() && candidates.contains_key(&kind) {
                if !ready.contains(kind) {
                    Step::Prepare
                } else {
                    Step::Create(candidates.remove(&kind).unwrap())
                }
            } else {
                Step::Search(change)
            }
        };
        let releasing = matches!(step, Step::Release);
        let creating = matches!(step, Step::Create(_));
        let cancel = matches!(step, Step::Prepare | Step::Create(_)).then(|| Admission {
            flag: Arc::new(AtomicBool::new(false)),
            input_checked_at,
            clock: shared.clock.clone(),
        });
        state.cancel = cancel.as_ref().map(Admission::flag_arc);
        state.status = Status::Running(kind);
        drop(state);
        if resumed {
            crate::log!("idle_prepare: resumed");
        }

        // A panic must not leave Running behind: holders would never see quiet.
        let mut shared_failure = false;
        let mut unavailable = None;
        let unit = std::panic::AssertUnwindSafe(|| {
            if releasing {
                return work.release_resources().map(|_| None);
            }
            let db = db.as_mut().expect("admission requires bookkeeping");
            match step {
                Step::Release => unreachable!(),
                Step::Bookkeeping(change) => {
                    shared_failure = true;
                    candidates.clear();
                    apply_plan_change(work, db, change)?;
                    Ok(None)
                }
                Step::Search(change) => {
                    // A change supersedes every unconsumed candidate.
                    if !change.is_empty() {
                        candidates.clear();
                    }
                    if change.inventory_only() {
                        gpu_wait = GpuWait::default();
                    }
                    shared_failure = change.discards_checks();
                    apply_plan_change(work, db, change)?;
                    shared_failure = false;
                    work.find_step(kind, db).map(Some)
                }
                Step::Prepare => {
                    let start = Instant::now();
                    let prepared = work.prepare(kind, cancel.as_ref().unwrap());
                    crate::log!(
                        "idle_prepare: {kind:?} preparation {prepared:?} {} ms",
                        start.elapsed().as_millis()
                    );
                    if let Preparation::Unavailable(reason) = prepared? {
                        unavailable = Some(reason);
                    }
                    Ok(None)
                }
                Step::Create(item) => {
                    match work.create(kind, item, cancel.as_ref().unwrap(), db)? {
                        CreateOutcome::Unreadable(item) => {
                            if !shared.stopping.load(Ordering::Acquire) {
                                shared_failure = true;
                                db.skip(kind, &item, SkipReason::UnreadableImage)?;
                                work.update_skipped_count(db)?;
                            }
                        }
                        CreateOutcome::ModelMissing => {
                            unavailable = Some(PreparationProblem::ModelMissing)
                        }
                        CreateOutcome::Created
                        | CreateOutcome::AlreadyExists
                        | CreateOutcome::Cancelled
                        | CreateOutcome::Interrupted => {}
                    }
                    Ok(None)
                }
            }
        });
        let started = Instant::now();
        let first_model_item = creating && kind.is_ai() && retained != Some(kind);
        let result = std::panic::catch_unwind(unit)
            .unwrap_or_else(|_| Err(Failure::Work("worker unit panicked".into())));

        if first_model_item && work.has_resources() {
            crate::log!(
                "idle_prepare: {kind:?} first model item {} ms",
                started.elapsed().as_millis()
            );
        }
        if creating {
            created += 1;
        }
        // Resource inspection is also outside the lock. Release is terminal
        // even on failure/panic; the backend's release must relinquish ownership.
        retained = (!releasing && work.has_resources()).then_some(kind);
        if let Err(failure) = &result {
            crate::log!("idle_prepare: {kind:?} stopped: {}", failure.log_word());
        }
        let uncounted = unavailable.is_some() && work.has_uncounted_changes(kind);
        let mut state = shared.state.lock().unwrap();
        state.cancel = None;
        match result {
            Err(failure) => {
                let all = shared_failure || matches!(failure, Failure::Database(_));
                if all {
                    state.fail_all(failure);
                } else {
                    *state.remaining(kind) = Remaining::Failed(failure);
                }
            }
            Ok(None) if unavailable.is_some() && state.pending.is_empty() => {
                if uncounted {
                    candidates.remove(&kind);
                } else {
                    *state.remaining(kind) = Remaining::Unavailable(unavailable.unwrap());
                }
            }
            Ok(Some(Search::Found(item))) => {
                candidates.insert(kind, item);
            }
            Ok(Some(Search::Exhausted)) if state.pending.is_empty() => {
                *state.remaining(kind) = Remaining::None
            }
            Ok(Some(Search::MissingDrive(drive))) if state.pending.is_empty() => {
                *state.remaining(kind) = Remaining::MissingDrive(drive)
            }
            _ => {}
        }
        if retained.is_none() && !matches!(state.status, Status::Stopping(_) | Status::Stopped) {
            publish_quiet(state);
        }
    }
}

fn publish_quiet(mut state: std::sync::MutexGuard<'_, State>) {
    state.status = Status::Ready;
    let waiters = state.take_quiet_waiters();
    drop(state);
    for wake in waiters {
        wake();
    }
}

fn lower_thread_priority() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        if SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL).is_err() {
            crate::log!("idle_prepare: SetThreadPriority(BelowNormal) failed");
        }
    }
}

#[cfg(test)]
mod tests;
