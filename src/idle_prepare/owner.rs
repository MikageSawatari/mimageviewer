//! One worker and one synchronized admission/hold boundary.

use super::db::{IdlePrepareDb, ItemStamp, SkipReason};
use super::decision::{
    Decision, Failure, Kind, KindState, Observation, Policy, Remaining, WaitReason, apply_gpu,
    decide,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
#[cfg(test)]
use std::time::Duration;
use std::time::Instant;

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

    fn gpu_condition(&mut self, _now: Instant, _running: bool) -> Option<(WaitReason, Instant)> {
        None
    }

    fn interrupt_gpu(&mut self) {}

    /// Only consulted with an admitted AI candidate, before GPU sampling.
    fn model_missing(&mut self) -> bool {
        false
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
    fn reset_plan(&mut self, db: &mut IdlePrepareDb) -> Result<(), Failure>;

    /// Reset only the AI tag review; the thumbnail cursor and counts survive.
    fn reset_auto_tags(&mut self, db: &mut IdlePrepareDb) -> Result<(), Failure>;
    fn reset_thumbnails(&mut self, db: &mut IdlePrepareDb) -> Result<(), Failure>;

    /// Drop any cached "not created" checks and unconsumed candidate while
    /// retaining the review position. Re-read the current chunk on resumption.
    fn discard_checks(&mut self);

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

// A single pending invalidation, consumed at the next search admission. A
// full review supersedes discarding checks, even if holds overlap a reset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum PlanChange {
    None,
    Arrived,
    Recheck,
    // Also discards checks for all kinds, so it subsumes Recheck.
    AutoTagReset,
    Reset,
    ThumbnailSettings,
    AutoTagSettings,
    Settings,
    RetrySkipped,
}

impl PlanChange {
    fn merge(self, other: Self) -> Self {
        use PlanChange::*;
        match (self, other) {
            (ThumbnailSettings, AutoTagReset | AutoTagSettings | Reset)
            | (AutoTagReset | AutoTagSettings | Reset, ThumbnailSettings)
            | (Reset, AutoTagSettings)
            | (AutoTagSettings, Reset) => Settings,
            _ => self.max(other),
        }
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
    holds: BTreeMap<u64, Option<Wake>>,
    next_hold: u64,
    revision: u64,
    activities: BTreeMap<u64, super::decision::AppReason>,
    next_activity: u64,
    playback: Vec<PlaybackSource>,
}

impl State {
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
        if reset {
            self.request_settings(targets, &[]);
        }
        self.set_targets(targets);
        self.policy = policy;
        self.revision += 1;
        reset || enabled_changed || self.needs_conditions()
    }

    fn request_reset(&mut self) {
        self.pending = self.pending.merge(PlanChange::Reset);
        self.mark_remaining();
    }

    fn request_auto_tag_reset(&mut self) {
        self.pending = self.pending.merge(PlanChange::AutoTagReset);
        let remaining = self.remaining(Kind::AutoTag);
        if !matches!(remaining, Remaining::Failed(_)) {
            *remaining = Remaining::Yes;
        }
    }

    fn request_settings(&mut self, targets: &[Kind], changed: &[Kind]) {
        for kind in &mut self.kinds {
            if changed.contains(&kind.kind) || kind.has_target != targets.contains(&kind.kind) {
                let change = match kind.kind {
                    Kind::Thumbnail => PlanChange::ThumbnailSettings,
                    Kind::AutoTag => PlanChange::AutoTagSettings,
                };
                self.pending = self.pending.merge(change);
                if !matches!(kind.remaining, Remaining::Failed(_)) {
                    kind.remaining = Remaining::Yes;
                }
            }
        }
    }

    fn mark_remaining(&mut self) {
        for kind in &mut self.kinds {
            if !matches!(kind.remaining, Remaining::Failed(_)) {
                kind.remaining = Remaining::Yes;
            }
        }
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
                    pending: PlanChange::Reset,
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
        let result = std::thread::Builder::new()
            .name("idle-prepare".into())
            .spawn(move || {
                lower_thread_priority();
                worker(&shared, work, data_dir);
            });
        if let Err(error) = result {
            crate::logger::log(format!("idle_prepare: worker start failed: {error}"));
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
        state.request_reset();
        self.shared.changed.notify_all();
    }

    pub(crate) fn invalidate_auto_tags(&self) {
        let mut state = self.shared.state.lock().unwrap();
        state.request_auto_tag_reset();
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
            state.pending = state.pending.merge(PlanChange::Arrived);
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
        state.request_reset();
        state.pending = PlanChange::RetrySkipped;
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
        self.shared.state.lock().unwrap().pending == PlanChange::AutoTagReset
    }

    #[cfg(test)]
    pub(crate) fn reset_pending_for_test(&self) -> bool {
        matches!(
            self.shared.state.lock().unwrap().pending,
            PlanChange::Reset | PlanChange::Settings | PlanChange::RetrySkipped
        )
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
        let mut state = self.shared.state.lock().unwrap();
        let id = state.next_hold;
        state.next_hold += 1;
        state.holds.insert(id, None);
        // Interrupt a condition deadline, but do not wake an exhausted worker.
        if state.needs_conditions() {
            self.shared.changed.notify_all();
        }
        IdleHold {
            shared: self.shared.clone(),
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
        state.request_reset();
        self.shared.changed.notify_all();
    }
    pub(crate) fn invalidate_auto_tags(&self) {
        let mut state = self.shared.state.lock().unwrap();
        state.request_auto_tag_reset();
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
            state.pending = state.pending.merge(PlanChange::Recheck);
            if state.needs_conditions()
                || (state.pending >= PlanChange::ThumbnailSettings && state.can_bookkeep())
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
    Release,
}

fn apply_plan_change(
    work: &mut impl Work,
    db: &mut IdlePrepareDb,
    change: PlanChange,
) -> Result<(), Failure> {
    match change {
        PlanChange::RetrySkipped => {
            db.retry_skipped()?;
            work.update_skipped_count(db)?;
            work.reset_plan(db)?;
        }
        PlanChange::Reset | PlanChange::Settings => work.reset_plan(db)?,
        PlanChange::AutoTagReset | PlanChange::AutoTagSettings => {
            work.discard_checks();
            work.reset_auto_tags(db)?;
        }
        PlanChange::ThumbnailSettings => {
            work.discard_checks();
            work.reset_thumbnails(db)?;
        }
        PlanChange::Recheck => work.discard_checks(),
        PlanChange::Arrived | PlanChange::None => {}
    }
    Ok(())
}

fn worker<W: Work>(shared: &Shared, mut work: W, data_dir: PathBuf) {
    crate::logger::log("idle_prepare: worker started");
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        worker_loop(shared, &mut work, data_dir);
    }))
    .is_err();
    // Resource ownership must end before the final quiet publication, even if
    // observation or GPU sampling panicked between admitted units.
    let cleanup_failed =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(work))).is_err();
    if failed || cleanup_failed {
        crate::logger::log("idle_prepare: worker stopped after panic");
    }
    shared.stopping.store(true, Ordering::Release);
    let mut state = shared
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if failed || cleanup_failed {
        state.fail_all(Failure::Work("idle preparation worker panicked".into()));
    }
    state.status = Status::Stopped;
    shared.state.clear_poison();
    let waiters = state.take_quiet_waiters();
    shared.changed.notify_all();
    drop(state);
    for wake in waiters {
        wake();
    }
    crate::logger::log("idle_prepare: worker ended");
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
            crate::logger::log(format!("idle_prepare: bookkeeping unavailable: {error:?}"));
            shared.state.lock().unwrap().fail_all(error);
            None
        }
    };
    let mut candidate: Option<(Kind, W::Candidate)> = None;
    let mut current = None;
    let mut created = 0;
    let mut retained = None;
    let mut last_reason = None;
    let mut gpu_active = false;
    let mut gpu_wait: Option<(WaitReason, Instant)> = None;
    loop {
        let (policy, revision) = {
            let state = shared.state.lock().unwrap();
            if matches!(state.status, Status::Stopped | Status::Stopping(_)) {
                break;
            }
            (state.policy.clone(), state.revision)
        };
        let observed = work.observe(&policy, shared.clock.now());
        let now = shared.clock.now();
        let mut state = shared.state.lock().unwrap();
        if matches!(state.status, Status::Stopped | Status::Stopping(_)) {
            break;
        }
        // A policy update during the observation cannot publish stale settings.
        if state.revision != revision {
            continue;
        }
        let preferred = current.filter(|_| created < 512);
        let mut decision = state.decision(now, &observed, preferred);
        let ai_candidate = candidate
            .as_ref()
            .is_some_and(|(kind, _)| *kind == Kind::AutoTag);
        if decision == Decision::Run(Kind::AutoTag)
            && state.pending == PlanChange::None
            && ai_candidate
        {
            drop(state);
            let missing = work.model_missing();
            state = shared.state.lock().unwrap();
            if matches!(state.status, Status::Stopped | Status::Stopping(_)) {
                break;
            }
            if state.revision != revision
                || state.pending != PlanChange::None
                || state.decision(now, &observed, preferred) != decision
            {
                continue;
            }
            if missing {
                *state.remaining(Kind::AutoTag) = Remaining::ModelMissing;
                continue;
            }
        }
        let ai_selected =
            |decision: &Decision| *decision == Decision::Run(Kind::AutoTag) && policy.wait_for_gpu;
        // A database-only search does not need GPU permission. A retained
        // model still needs monitoring, even when the next unit is a search.
        let needs_gpu = |decision: &Decision, pending: PlanChange| {
            ai_selected(decision)
                && pending <= PlanChange::Arrived
                && (retained == Some(Kind::AutoTag)
                    || (pending == PlanChange::None
                        && candidate
                            .as_ref()
                            .is_some_and(|(kind, _)| *kind == Kind::AutoTag)))
        };
        let interrupts_gpu = |decision: &Decision, pending: PlanChange| {
            !ai_selected(decision) || pending > PlanChange::Arrived
        };
        let check_gpu = needs_gpu(&decision, state.pending);
        let interrupt_gpu = gpu_active && interrupts_gpu(&decision, state.pending);
        let mut now = now;
        if check_gpu || interrupt_gpu {
            drop(state);
            if check_gpu {
                gpu_wait = work.gpu_condition(now, retained == Some(Kind::AutoTag));
                gpu_active = true;
            } else {
                work.interrupt_gpu();
                gpu_active = false;
                gpu_wait = None;
            }
            now = shared.clock.now();
            state = shared.state.lock().unwrap();
            if matches!(state.status, Status::Stopped | Status::Stopping(_)) {
                break;
            }
            if state.revision != revision {
                continue;
            }
            // Holds and inventory notices can arrive during the PDH sample.
            // Re-evaluate against the current admission state before permitting work.
            let fresh = state.decision(now, &observed, preferred);
            let fresh_check = needs_gpu(&fresh, state.pending);
            if gpu_active && interrupts_gpu(&fresh, state.pending) {
                drop(state);
                work.interrupt_gpu();
                gpu_active = false;
                gpu_wait = None;
                continue;
            }
            if fresh_check != check_gpu {
                // A plain inventory notice preserves the sample history but
                // supersedes this candidate; search before sampling again.
                continue;
            }
            decision = fresh;
        }
        // A model may have been released because of GPU load immediately
        // before a search. Observe that wait's deadline without sampling during
        // the search; new pending work supersedes it.
        let gpu = if check_gpu {
            gpu_wait.clone()
        } else if state.pending == PlanChange::None {
            gpu_wait.as_ref().filter(|(_, until)| now < *until).cloned()
        } else {
            None
        };
        decision = apply_gpu(decision, &state.kinds, gpu);
        let interrupt_for_thumbnail = gpu_active && decision == Decision::Run(Kind::Thumbnail);
        // A committed settings change invalidates persisted counts even while
        // the feature is disabled or waiting for conditions. Explicit Retry
        // also edits only idle_prepare.db. Neither operation inspects images.
        let bookkeeping = matches!(decision, Decision::Wait { .. })
            && state.pending >= PlanChange::ThumbnailSettings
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
                || state.pending >= PlanChange::Recheck
        });
        let kind = match decision {
            _ if release => retained.unwrap(),
            Decision::Run(kind) => kind,
            Decision::Wait { .. } if bookkeeping => Kind::PRIORITY[0],
            Decision::Wait { reason, until } => {
                if last_reason.as_ref() != Some(&reason) {
                    last_reason = Some(reason.clone());
                    drop(state);
                    crate::logger::log(format!("idle_prepare: waiting {reason:?}"));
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
            let change = std::mem::replace(&mut state.pending, PlanChange::None);
            if bookkeeping {
                Step::Bookkeeping(change)
            } else if change == PlanChange::None
                && candidate.as_ref().is_some_and(|(owner, _)| *owner == kind)
            {
                Step::Create(candidate.take().unwrap().1)
            } else {
                Step::Search(change)
            }
        };
        let releasing = matches!(step, Step::Release);
        let creating = matches!(step, Step::Create(_));
        state.status = Status::Running(kind);
        drop(state);
        if interrupt_for_thumbnail {
            work.interrupt_gpu();
            gpu_active = false;
            gpu_wait = None;
        }
        if resumed {
            crate::logger::log("idle_prepare: resumed");
        }

        // A panic must not leave Running behind: holders would never see quiet.
        let mut shared_failure = false;
        let mut model_missing = false;
        let unit = std::panic::AssertUnwindSafe(|| {
            if releasing {
                return work.release_resources().map(|_| None);
            }
            let db = db.as_mut().expect("admission requires bookkeeping");
            match step {
                Step::Release => unreachable!(),
                Step::Bookkeeping(change) => {
                    shared_failure = true;
                    candidate = None;
                    apply_plan_change(work, db, change)?;
                    Ok(None)
                }
                Step::Search(change) => {
                    // Drop stale local candidates outside the mutex.
                    candidate = None;
                    if change == PlanChange::Arrived {
                        gpu_wait = None;
                    }
                    shared_failure = change >= PlanChange::Recheck;
                    apply_plan_change(work, db, change)?;
                    shared_failure = false;
                    work.find_step(kind, db).map(Some)
                }
                Step::Create(item) => {
                    match work.create(kind, item, db)? {
                        CreateOutcome::Unreadable(item) => {
                            if !shared.stopping.load(Ordering::Acquire) {
                                shared_failure = true;
                                db.skip(kind, &item, SkipReason::UnreadableImage)?;
                                work.update_skipped_count(db)?;
                            }
                        }
                        CreateOutcome::ModelMissing => model_missing = true,
                        CreateOutcome::Created
                        | CreateOutcome::AlreadyExists
                        | CreateOutcome::Cancelled => {}
                    }
                    Ok(None)
                }
            }
        });
        let result = std::panic::catch_unwind(unit)
            .unwrap_or_else(|_| Err(Failure::Work("worker unit panicked".into())));

        if creating {
            created += 1;
        }
        // Resource inspection is also outside the lock. Release is terminal
        // even on failure/panic; the backend's release must relinquish ownership.
        retained = (!releasing && work.has_resources()).then_some(kind);
        if let Err(failure) = &result {
            crate::logger::log(format!("idle_prepare: {kind:?} stopped: {failure:?}"));
        }
        let mut state = shared.state.lock().unwrap();
        match result {
            Err(failure) => {
                let all = shared_failure || matches!(failure, Failure::Database(_));
                if all {
                    state.fail_all(failure);
                } else {
                    *state.remaining(kind) = Remaining::Failed(failure);
                }
            }
            Ok(None) if model_missing && state.pending == PlanChange::None => {
                *state.remaining(kind) = Remaining::ModelMissing;
            }
            Ok(Some(Search::Found(item))) => candidate = Some((kind, item)),
            Ok(Some(Search::Exhausted)) if state.pending == PlanChange::None => {
                *state.remaining(kind) = Remaining::None
            }
            Ok(Some(Search::MissingDrive(drive))) if state.pending == PlanChange::None => {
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
            crate::logger::log("idle_prepare: SetThreadPriority(BelowNormal) failed");
        }
    }
}

#[cfg(test)]
mod tests;
