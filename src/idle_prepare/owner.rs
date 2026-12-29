//! One worker and one synchronized admission/hold boundary.

use super::db::{IdlePrepareDb, ItemStamp, SkipReason};
use super::decision::{
    Decision, Failure, Kind, KindState, Observation, Policy, Remaining, WaitReason, decide,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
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
}

/// Owned by the worker. The implementation keeps its review cursor in memory.
/// All methods run outside the admission mutex.
/// Between units, retain only the cursor and inert bookkeeping. In particular,
/// catalog handles/leases that conflict with manual work must be released
/// before returning: the owner can become quiet as soon as the unit returns.
pub(crate) trait Work: Send + 'static {
    type Candidate;

    /// Read only scheduling observations (no candidate/storage work). Called
    /// again after a deadline/notification and before admitting each unit.
    fn observe(&mut self, policy: &Policy, now: Instant) -> Observation;

    /// Bounded bookkeeping only; inventory traversal belongs to find_step.
    fn reset_plan(&mut self, db: &mut IdlePrepareDb) -> Result<(), Failure>;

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
    Reset,
    RetrySkipped,
}

type Wake = Box<dyn FnOnce() + Send + 'static>;

struct State {
    policy: Policy,
    kind: KindState,
    status: Status,
    pending: PlanChange,
    holds: BTreeMap<u64, Option<Wake>>,
    next_hold: u64,
}

impl State {
    fn needs_conditions(&self) -> bool {
        self.policy.enabled
            && self.kind.has_target
            && matches!(
                self.kind.remaining,
                Remaining::Yes | Remaining::MissingDrive(_)
            )
    }

    fn request_reset(&mut self) {
        self.pending = self.pending.max(PlanChange::Reset);
        if !matches!(self.kind.remaining, Remaining::Failed(_)) {
            self.kind.remaining = Remaining::Yes;
        }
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
}

pub(crate) struct IdlePrepareOwner {
    shared: Arc<Shared>,
}

impl IdlePrepareOwner {
    pub(crate) fn new(policy: Policy, has_target: bool) -> Self {
        Self::with_clock(policy, has_target, Arc::new(SystemClock))
    }

    pub(crate) fn with_clock(policy: Policy, has_target: bool, clock: Arc<dyn Clock>) -> Self {
        Self {
            shared: Arc::new(Shared {
                state: Mutex::new(State {
                    policy,
                    kind: KindState {
                        kind: Kind::Thumbnail,
                        has_target,
                        remaining: Remaining::Yes,
                    },
                    status: Status::NotStarted,
                    pending: PlanChange::Reset,
                    holds: BTreeMap::new(),
                    next_hold: 0,
                }),
                changed: Condvar::new(),
                clock,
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

    /// Publish App-side blockers. A changed target set requires a full review.
    pub(crate) fn set_policy(&self, policy: Policy, has_target: bool) {
        let mut state = self.shared.state.lock().unwrap();
        if state.kind.has_target == has_target && state.policy == policy {
            return;
        }
        let reset = state.kind.has_target != has_target
            || state.policy.enabled != policy.enabled
            || state.policy.allow_in_tray != policy.allow_in_tray
            || state.policy.allow_battery != policy.allow_battery;
        if reset {
            state.request_reset();
        }
        state.kind.has_target = has_target;
        state.policy = policy;
        if reset || state.needs_conditions() {
            self.shared.changed.notify_all();
        }
    }

    /// Full review requested by a settings/target change. A fatal error remains
    /// latched until the next application startup.
    pub(crate) fn invalidate_plan(&self) {
        let mut state = self.shared.state.lock().unwrap();
        state.request_reset();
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
            state.pending = state.pending.max(PlanChange::Arrived);
            if !matches!(state.kind.remaining, Remaining::Failed(_)) {
                state.kind.remaining = Remaining::Yes;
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

    pub(crate) fn status(&self) -> Status {
        self.shared.state.lock().unwrap().status.clone()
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
        let mut state = self.shared.state.lock().unwrap();
        state.status = match state.status {
            Status::Running(kind) | Status::Stopping(kind) => Status::Stopping(kind),
            _ => Status::Stopped,
        };
        self.shared.changed.notify_all();
    }
}

impl Drop for IdlePrepareOwner {
    fn drop(&mut self) {
        self.stop();
    }
}

pub(crate) struct IdleHold {
    shared: Arc<Shared>,
    id: u64,
}

impl IdleHold {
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
            state.pending = state.pending.max(PlanChange::Recheck);
            if state.needs_conditions() {
                self.shared.changed.notify_all();
            }
        }
        // A callback can capture a resource whose destructor re-enters us.
        drop(state);
        drop(waiter);
    }
}

enum Step<C> {
    Search(PlanChange),
    Create(C),
}

fn worker<W: Work>(shared: &Shared, mut work: W, data_dir: PathBuf) {
    let mut db = None;
    let mut candidate = None;
    loop {
        let policy = {
            let state = shared.state.lock().unwrap();
            if state.status == Status::Stopped {
                return;
            }
            state.policy.clone()
        };
        let observed = work.observe(&policy, shared.clock.now());
        let now = shared.clock.now();
        let mut state = shared.state.lock().unwrap();
        if state.status == Status::Stopped {
            return;
        }
        // A policy update during the observation cannot publish stale settings.
        if state.policy != policy {
            continue;
        }
        let decision = decide(
            now,
            &state.policy,
            std::slice::from_ref(&state.kind),
            !state.holds.is_empty(),
            &observed,
        );
        let kind = match decision {
            Decision::Run(kind) => kind,
            Decision::Wait { reason, until } => {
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
                    // Only a due source-drive deadline makes its review cursor
                    // eligible again. Other conditions are freshly observed.
                    if timeout.timed_out()
                        && let WaitReason::SourceDriveMissing { drive, .. } = reason
                        && state.kind.remaining == Remaining::MissingDrive(drive)
                    {
                        state.kind.remaining = Remaining::Yes;
                    }
                } else {
                    drop(shared.changed.wait(state).unwrap());
                }
                continue;
            }
        };
        // The same critical section owns both the decision and the permit.
        // Searching and creating are distinct permits, so a hold between them
        // prevents the create even if the search found an unconsumed candidate.
        let change = std::mem::replace(&mut state.pending, PlanChange::None);
        let step = if change == PlanChange::None
            && let Some(item) = candidate.take()
        {
            Step::Create(item)
        } else {
            Step::Search(change)
        };
        state.status = Status::Running(kind);
        drop(state);

        // A panic must not leave Running behind: holders would never see quiet.
        let unit = std::panic::AssertUnwindSafe(|| {
            if db.is_none() {
                db = Some(IdlePrepareDb::open(&data_dir)?);
            }
            let db = db.as_mut().unwrap();
            match step {
                Step::Search(change) => {
                    // Drop stale local candidates outside the mutex.
                    candidate = None;
                    match change {
                        PlanChange::RetrySkipped => {
                            db.retry_skipped()?;
                            work.reset_plan(db)?;
                        }
                        PlanChange::Reset => work.reset_plan(db)?,
                        PlanChange::Recheck => work.discard_checks(),
                        PlanChange::Arrived | PlanChange::None => {}
                    }
                    work.find_step(kind, db).map(Some)
                }
                Step::Create(item) => {
                    match work.create(kind, item, db)? {
                        CreateOutcome::Unreadable(item) => {
                            db.skip(kind, &item, SkipReason::UnreadableImage)?
                        }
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

        if let Err(failure) = &result {
            crate::logger::log(format!("idle_prepare: {kind:?} stopped: {failure:?}"));
        }
        let mut state = shared.state.lock().unwrap();
        match result {
            Err(failure) => state.kind.remaining = Remaining::Failed(failure),
            Ok(Some(Search::Found(item))) => candidate = Some(item),
            Ok(Some(Search::Exhausted)) if state.pending == PlanChange::None => {
                state.kind.remaining = Remaining::None
            }
            Ok(Some(Search::MissingDrive(drive))) if state.pending == PlanChange::None => {
                state.kind.remaining = Remaining::MissingDrive(drive)
            }
            _ => {}
        }
        state.status = if matches!(state.status, Status::Stopping(_)) {
            Status::Stopped
        } else {
            Status::Ready
        };
        let waiters = state.take_quiet_waiters();
        drop(state);
        for wake in waiters {
            wake();
        }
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
