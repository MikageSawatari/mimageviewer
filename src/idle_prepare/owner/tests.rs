use super::*;
use crate::idle_prepare::db::Counts;
use crate::idle_prepare::decision::{AppReason, CONDITION_INTERVAL, Power};
use std::sync::mpsc::{Receiver, Sender, channel};

// These limits are failure bounds on handshakes, not delays used to advance time.
const TWO_KINDS: &[Kind] = &[Kind::Thumbnail, Kind::AutoTag];
const LIMIT: Duration = Duration::from_secs(10);

struct FakeClock {
    now: Mutex<Instant>,
    automatic_deadlines: bool,
    deadlines: Sender<Instant>,
}

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        *self.now.lock().unwrap()
    }

    fn wait_duration(&self, now: Instant, until: Instant) -> Duration {
        self.deadlines.send(until).unwrap();
        if self.automatic_deadlines {
            *self.now.lock().unwrap() = until;
            Duration::ZERO
        } else {
            until.saturating_duration_since(now)
        }
    }
}

type SearchReply = Sender<Result<Search<usize>, Failure>>;
type CreateReply = Sender<Result<CreateOutcome, Failure>>;

#[derive(Debug)]
enum Event {
    Reset,
    Recheck,
    Search(usize, SearchReply),
    Create(usize, CreateReply),
    Exited,
}

struct FakeWork {
    events: Sender<Event>,
    cursor: usize,
    idle_until: Instant,
    battery_until: Instant,
    observe_gate: Option<(Sender<()>, Receiver<()>)>,
    fail_db: bool,
}

impl Work for FakeWork {
    type Candidate = usize;

    fn observe(&mut self, _: &Policy, now: Instant) -> Observation {
        if let Some((arrived, resume)) = self.observe_gate.take() {
            arrived.send(()).unwrap();
            resume.recv_timeout(LIMIT).unwrap();
        }
        Observation {
            idle_until: self.idle_until,
            power: if now < self.battery_until {
                Power::Battery
            } else {
                Power::Ac
            },
            drive_problem: None,
        }
    }

    fn reset_plan(&mut self, _kinds: KindSet, db: &mut IdlePrepareDb) -> Result<(), Failure> {
        self.cursor = 0;
        self.events.send(Event::Reset).unwrap();
        if self.fail_db {
            // An actual SQLite write rejected by the schema constraint.
            db.save_counts(
                uuid::Uuid::from_u128(1),
                Kind::Thumbnail,
                Counts {
                    target: 1,
                    completed: 2,
                    counted_at_ms: 0,
                },
            )?;
        }
        Ok(())
    }

    fn discard_checks(&mut self) {
        self.events.send(Event::Recheck).unwrap();
    }

    fn find_step(&mut self, _: Kind, _: &mut IdlePrepareDb) -> Result<Search<usize>, Failure> {
        let (reply, result) = channel();
        self.events.send(Event::Search(self.cursor, reply)).unwrap();
        let result = result.recv_timeout(LIMIT).unwrap()?;
        if matches!(result, Search::More) {
            self.cursor += 1;
        }
        Ok(result)
    }

    fn create(
        &mut self,
        kind: Kind,
        item: usize,
        _cancel: &Admission,
        db: &mut IdlePrepareDb,
    ) -> Result<CreateOutcome, Failure> {
        assert_eq!(item, self.cursor);
        let stamp = ItemStamp {
            item_key: format!("q:/fiction/{item}.jpg"),
            body_mtime_ms: 1,
            body_size: 2,
        };
        let (reply, result) = channel();
        let result = db.with_read_marker(kind, &stamp, || {
            self.events.send(Event::Create(item, reply)).unwrap();
            result.recv_timeout(LIMIT).unwrap()
        })??;
        if !matches!(result, CreateOutcome::Cancelled) {
            self.cursor += 1;
        }
        Ok(result)
    }
}

impl Drop for FakeWork {
    fn drop(&mut self) {
        let _ = self.events.send(Event::Exited);
    }
}

struct Harness {
    owner: IdlePrepareOwner,
    clock: Arc<FakeClock>,
    deadlines: Receiver<Instant>,
    events: Receiver<Event>,
    work: Option<FakeWork>,
    dir: tempfile::TempDir,
}

fn policy() -> Policy {
    Policy {
        enabled: true,
        ..Policy::default()
    }
}

impl Harness {
    fn new(automatic_deadlines: bool) -> Self {
        let now = Instant::now();
        let (deadline_tx, deadlines) = channel();
        let clock = Arc::new(FakeClock {
            now: Mutex::new(now),
            automatic_deadlines,
            deadlines: deadline_tx,
        });
        let (events_tx, events) = channel();
        Self {
            owner: IdlePrepareOwner::with_clock(policy(), &[Kind::Thumbnail], clock.clone()),
            clock,
            deadlines,
            events,
            work: Some(FakeWork {
                events: events_tx,
                cursor: 0,
                idle_until: now,
                battery_until: now,
                observe_gate: None,
                fail_db: false,
            }),
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn start(&mut self) {
        self.owner
            .start(self.work.take().unwrap(), self.dir.path().to_path_buf())
            .unwrap();
    }

    fn event(&self) -> Event {
        self.events.recv_timeout(LIMIT).expect("worker event")
    }

    fn reset(&self) {
        assert!(matches!(self.event(), Event::Reset));
    }

    fn recheck(&self) {
        assert!(matches!(self.event(), Event::Recheck));
    }

    fn search(&self, expected: usize) -> SearchReply {
        let Event::Search(cursor, reply) = self.event() else {
            panic!("expected search")
        };
        assert_eq!(cursor, expected);
        reply
    }

    fn create(&self, expected: usize) -> CreateReply {
        self.search(expected)
            .send(Ok(Search::Found(expected)))
            .unwrap();
        let Event::Create(item, reply) = self.event() else {
            panic!("expected create")
        };
        assert_eq!(item, expected);
        reply
    }

    fn waiting(&self, predicate: impl Fn(&WaitReason) -> bool) -> Option<Instant> {
        let shared = &self.owner.shared;
        let state = shared.state.lock().unwrap();
        let (state, _) = shared.changed.wait_timeout_while(state, LIMIT, |state| {
            !matches!(&state.status, Status::Waiting { reason, .. } if predicate(reason))
        }).unwrap();
        match &state.status {
            Status::Waiting { reason, until } if predicate(reason) => *until,
            status => panic!("expected waiting status, got {status:?}"),
        }
    }

    fn finish(&self) {
        self.owner.stop();
        assert!(matches!(self.event(), Event::Exited));
        self.owner
            .wait_for_status_for_test(|status| *status == Status::Stopped);
    }
}

#[test]
fn hold_before_admission_prevents_even_the_first_search() {
    let mut h = Harness::new(false);
    let (observing, arrived) = channel();
    let (resume, gate) = channel();
    h.work.as_mut().unwrap().observe_gate = Some((observing, gate));
    h.start();
    arrived.recv_timeout(LIMIT).unwrap();
    let hold = h.owner.hold();
    assert!(hold.is_quiet());
    resume.send(()).unwrap();
    assert_eq!(h.waiting(|r| *r == WaitReason::Held), None);
    assert!(h.events.try_recv().is_err());
    drop(hold);
    h.reset();
    h.search(0).send(Ok(Search::Exhausted)).unwrap();
    h.waiting(|r| *r == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn inventory_arrival_during_search_overrides_exhaustion_without_reset() {
    let mut h = Harness::new(false);
    h.start();
    h.reset();
    h.search(0).send(Ok(Search::More)).unwrap();
    let searching = h.search(1);
    let wake = h.owner.inventory_waker();
    wake();
    searching.send(Ok(Search::Exhausted)).unwrap();
    h.search(1).send(Ok(Search::Exhausted)).unwrap();
    assert_eq!(h.waiting(|r| *r == WaitReason::NoRemaining), None);
    assert!(h.deadlines.try_recv().is_err());
    wake();
    h.search(1).send(Ok(Search::Exhausted)).unwrap();
    assert_eq!(h.waiting(|r| *r == WaitReason::NoRemaining), None);
    h.finish();
}

#[test]
fn retry_skipped_clears_db_on_worker_then_resets_plan() {
    let mut h = Harness::new(false);
    h.start();
    h.reset();
    let stamp = ItemStamp {
        item_key: "q:/fiction/0.jpg".into(),
        body_mtime_ms: 1,
        body_size: 2,
    };
    h.create(0)
        .send(Ok(CreateOutcome::Unreadable(stamp)))
        .unwrap();
    h.search(1).send(Ok(Search::Exhausted)).unwrap();
    h.waiting(|r| *r == WaitReason::NoRemaining);
    let conn = rusqlite::Connection::open_with_flags(
        h.dir.path().join("idle_prepare.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let skipped = || {
        conn.query_row("SELECT count(*) FROM skipped", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    assert_eq!(skipped(), 1);
    h.owner.retry_skipped();
    h.reset();
    assert_eq!(skipped(), 0);
    h.search(0).send(Ok(Search::Exhausted)).unwrap();
    h.waiting(|r| *r == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn hold_between_search_and_create_discards_the_unconsumed_candidate() {
    let mut h = Harness::new(false);
    h.start();
    h.reset();
    let search = h.search(0);
    let hold = h.owner.hold();
    assert!(!hold.is_quiet());
    search.send(Ok(Search::Found(0))).unwrap();
    assert_eq!(h.waiting(|r| *r == WaitReason::Held), None);
    assert!(hold.is_quiet());
    assert!(h.events.try_recv().is_err());
    drop(hold);
    h.recheck();
    // Manual creation could have made this candidate unnecessary.
    h.search(0).send(Ok(Search::Exhausted)).unwrap();
    h.waiting(|r| *r == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn create_finishes_before_quiet_and_two_holds_resume_only_after_both_drop() {
    let mut h = Harness::new(false);
    h.start();
    h.reset();
    let create = h.create(0);
    let a = h.owner.hold();
    let b = h.owner.hold();
    assert!(!a.is_quiet());
    assert!(!b.is_quiet());
    let (wake, notified) = channel();
    let shared = h.owner.shared.clone();
    a.notify_when_quiet(move || {
        // Re-enter the state: notification must run outside the mutex.
        assert!(shared.state.lock().unwrap().status.is_quiet());
        wake.send(()).unwrap();
    });
    assert!(notified.try_recv().is_err());
    create.send(Ok(CreateOutcome::Created)).unwrap();
    notified.recv_timeout(LIMIT).unwrap();
    assert!(a.is_quiet());
    assert!(b.is_quiet());
    assert_eq!(h.waiting(|r| *r == WaitReason::Held), None);
    assert!(notified.try_recv().is_err());
    drop(a);
    assert!(h.events.try_recv().is_err());
    drop(b);
    h.recheck();
    h.create(1).send(Ok(CreateOutcome::AlreadyExists)).unwrap();
    h.search(2).send(Ok(Search::Exhausted)).unwrap();
    h.waiting(|r| *r == WaitReason::NoRemaining);
    assert!(notified.try_recv().is_err());
    h.finish();
}

#[test]
fn search_pauses_at_chunk_boundary_and_resumes_at_saved_position() {
    let mut h = Harness::new(false);
    h.start();
    h.reset();
    let search = h.search(0);
    let hold = h.owner.hold();
    search.send(Ok(Search::More)).unwrap();
    h.waiting(|r| *r == WaitReason::Held);
    assert!(hold.is_quiet());
    // Register after the transition; no lost wake.
    let (wake, notified) = channel();
    hold.notify_when_quiet(move || wake.send(()).unwrap());
    notified.recv_timeout(LIMIT).unwrap();
    assert!(h.events.try_recv().is_err());
    drop(hold);
    h.recheck();
    h.search(1).send(Ok(Search::Exhausted)).unwrap();
    h.waiting(|r| *r == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn returned_hold_even_during_a_search_invalidates_its_negative_checks() {
    let mut h = Harness::new(false);
    h.start();
    h.reset();
    let search = h.search(0);
    let hold = h.owner.hold();
    let (wake, notified) = channel();
    hold.notify_when_quiet(move || wake.send(()).unwrap());
    // The waiting operation was cancelled before the search quieted.
    drop(hold);
    search.send(Ok(Search::Found(0))).unwrap();
    h.recheck();
    assert!(notified.try_recv().is_err());
    h.search(0).send(Ok(Search::Exhausted)).unwrap();
    h.waiting(|r| *r == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn holds_are_safe_before_start_and_after_shutdown() {
    let mut h = Harness::new(false);
    let hold = h.owner.hold();
    assert!(hold.is_quiet());
    let (wake, notified) = channel();
    hold.notify_when_quiet(move || wake.send(()).unwrap());
    notified.recv_timeout(LIMIT).unwrap();
    h.start();
    h.waiting(|r| *r == WaitReason::Held);
    h.finish();
    let after = h.owner.hold();
    assert!(after.is_quiet());
    drop(h);
    assert!(hold.is_quiet());
    drop(hold);
    drop(after);
}

#[test]
fn exhausted_sleeps_without_deadline_until_full_review_is_requested() {
    let mut h = Harness::new(true);
    h.start();
    h.reset();
    h.search(0).send(Ok(Search::Exhausted)).unwrap();
    assert_eq!(h.waiting(|r| *r == WaitReason::NoRemaining), None);
    // Even an auto-advancing clock has no deadline to advance to.
    assert!(h.deadlines.try_recv().is_err());
    let hold = h.owner.hold();
    drop(hold);
    let mut blocked = policy();
    blocked.app_reasons.insert(AppReason::VisibleLoading);
    h.owner.set_policy(blocked, &[Kind::Thumbnail]);
    h.owner.set_policy(policy(), &[Kind::Thumbnail]);
    assert!(h.events.try_recv().is_err());
    h.owner.invalidate_plan();
    h.reset();
    h.search(0).send(Ok(Search::Exhausted)).unwrap();
    h.waiting(|r| *r == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn idle_and_non_notifying_conditions_wake_at_their_deadlines() {
    let mut h = Harness::new(true);
    let start = h.clock.now();
    let idle_until = start + Duration::from_secs(12);
    let battery_until = idle_until + CONDITION_INTERVAL;
    h.work.as_mut().unwrap().idle_until = idle_until;
    h.work.as_mut().unwrap().battery_until = battery_until;
    h.start();
    assert_eq!(h.deadlines.recv_timeout(LIMIT).unwrap(), idle_until);
    assert_eq!(h.deadlines.recv_timeout(LIMIT).unwrap(), battery_until);
    h.reset();
    h.search(0).send(Ok(Search::Exhausted)).unwrap();
    assert_eq!(h.clock.now(), battery_until);
    h.waiting(|r| *r == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn missing_source_is_rechecked_at_deadline_without_restarting_whole_plan() {
    let mut h = Harness::new(true);
    let start = h.clock.now();
    h.start();
    h.reset();
    h.search(0).send(Ok(Search::More)).unwrap();
    h.search(1)
        .send(Ok(Search::MissingDrive(PathBuf::from("Q:/"))))
        .unwrap();
    assert_eq!(
        h.deadlines.recv_timeout(LIMIT).unwrap(),
        start + CONDITION_INTERVAL
    );
    h.search(1).send(Ok(Search::Exhausted)).unwrap();
    h.waiting(|r| *r == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn app_reason_stops_after_one_item_and_notification_resumes() {
    let mut h = Harness::new(false);
    h.start();
    h.reset();
    let create = h.create(0);
    let mut blocked = policy();
    blocked.app_reasons.insert(AppReason::Playback);
    h.owner.set_policy(blocked, &[Kind::Thumbnail]);
    create.send(Ok(CreateOutcome::Created)).unwrap();
    assert_eq!(
        h.waiting(|r| *r == WaitReason::App(AppReason::Playback)),
        None
    );
    assert!(h.events.try_recv().is_err());
    h.owner.set_policy(policy(), &[Kind::Thumbnail]);
    h.search(1).send(Ok(Search::Exhausted)).unwrap();
    h.waiting(|r| *r == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn settings_change_during_create_takes_precedence_over_hold_recheck() {
    let mut h = Harness::new(false);
    h.start();
    h.reset();
    let create = h.create(0);
    let hold = h.owner.hold();
    h.owner.invalidate_plan();
    create.send(Ok(CreateOutcome::Created)).unwrap();
    h.waiting(|r| *r == WaitReason::Held);
    drop(hold);
    h.reset();
    h.search(0).send(Ok(Search::Exhausted)).unwrap();
    h.waiting(|r| *r == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn plan_change_during_search_does_not_publish_old_exhaustion_or_candidate() {
    for found in [true, false] {
        let mut h = Harness::new(false);
        h.start();
        h.reset();
        let search = h.search(0);
        h.owner.invalidate_plan();
        let result = if found {
            Search::Found(0)
        } else {
            Search::Exhausted
        };
        search.send(Ok(result)).unwrap();
        h.reset();
        h.search(0).send(Ok(Search::Exhausted)).unwrap();
        h.waiting(|r| *r == WaitReason::NoRemaining);
        h.finish();
    }
}

#[test]
fn stop_returns_while_create_is_running_and_never_admits_another_item() {
    let mut h = Harness::new(false);
    h.start();
    h.reset();
    let create = h.create(0);
    h.owner.stop();
    assert_eq!(h.owner.status(), Status::Stopping(Kind::Thumbnail));
    let hold = h.owner.hold();
    assert!(!hold.is_quiet());
    let (wake, notified) = channel();
    hold.notify_when_quiet(move || wake.send(()).unwrap());
    create.send(Ok(CreateOutcome::Cancelled)).unwrap();
    notified.recv_timeout(LIMIT).unwrap();
    assert!(hold.is_quiet());
    assert!(matches!(h.event(), Event::Exited));
    h.owner
        .wait_for_status_for_test(|status| *status == Status::Stopped);
}

#[test]
fn fatal_failure_latches_across_full_review_requests() {
    let mut h = Harness::new(false);
    h.start();
    h.reset();
    let failure = Failure::Work("fictional save failure".into());
    h.create(0).send(Err(failure.clone())).unwrap();
    let reason = WaitReason::Failed {
        kind: Kind::Thumbnail,
        failure,
    };
    assert_eq!(h.waiting(|r| *r == reason), None);
    h.owner.invalidate_plan();
    assert!(matches!(
        h.owner.shared.state.lock().unwrap().kinds[0].remaining,
        Remaining::Failed(_)
    ));
    assert_eq!(h.waiting(|r| *r == reason), None);
    assert!(h.events.try_recv().is_err());
    h.finish();
}

#[test]
fn sqlite_write_failure_stops_kind() {
    let mut h = Harness::new(false);
    h.work.as_mut().unwrap().fail_db = true;
    h.start();
    h.reset();
    assert_eq!(
        h.waiting(|r| matches!(
            r,
            WaitReason::Failed {
                failure: Failure::Database(_),
                ..
            }
        )),
        None
    );
    assert!(h.events.try_recv().is_err());
    h.finish();
}

#[test]
fn panic_in_a_unit_stops_the_kind_and_releases_waiting_holders() {
    let mut h = Harness::new(false);
    h.start();
    h.reset();
    let create = h.create(0);
    let hold = h.owner.hold();
    let (wake, notified) = channel();
    hold.notify_when_quiet(move || wake.send(()).unwrap());
    // FakeWork unwraps the reply, so a dropped sender panics inside the unit.
    drop(create);
    notified.recv_timeout(LIMIT).unwrap();
    assert!(hold.is_quiet());
    let failed = |r: &WaitReason| {
        matches!(
            r,
            WaitReason::Failed {
                failure: Failure::Work(_),
                ..
            }
        )
    };
    assert_eq!(h.waiting(failed), None);
    drop(hold);
    assert!(h.events.try_recv().is_err());
    h.finish();
}

#[test]
fn unreadable_image_is_recorded_and_worker_continues() {
    let mut h = Harness::new(false);
    let stamp = ItemStamp {
        item_key: "q:/fiction/0.jpg".into(),
        body_mtime_ms: 1,
        body_size: 2,
    };
    h.start();
    h.reset();
    h.create(0)
        .send(Ok(CreateOutcome::Unreadable(stamp.clone())))
        .unwrap();
    h.search(1).send(Ok(Search::Exhausted)).unwrap();
    h.waiting(|r| *r == WaitReason::NoRemaining);
    h.finish();
    let db = IdlePrepareDb::open(h.dir.path()).unwrap();
    assert!(db.is_skipped(Kind::Thumbnail, &stamp).unwrap());
}

#[test]
fn worker_activity_drops_without_app_frame_and_two_activities_do_not_release_each_other() {
    let mut h = Harness::new(false);
    h.start();
    h.reset();
    let create = h.create(0);
    let first = h.owner.activity(AppReason::FileOperation);
    let second = h.owner.activity(AppReason::FileOperation);
    create.send(Ok(CreateOutcome::Created)).unwrap();
    h.waiting(|r| *r == WaitReason::App(AppReason::FileOperation));
    drop(first);
    assert!(h.events.try_recv().is_err());
    drop(second);
    h.search(1).send(Ok(Search::Exhausted)).unwrap();
    h.waiting(|r| *r == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn worker_playback_sources_wake_without_a_frame_and_keep_sibling_playback() {
    use std::sync::atomic::AtomicU64;
    let mut h = Harness::new(false);
    let clock_a = Arc::new(crate::video::clock::AvClock::new(
        1.0,
        Arc::new(AtomicU64::new(0)),
    ));
    let clock_b = Arc::new(crate::video::clock::AvClock::new(
        1.0,
        Arc::new(AtomicU64::new(0)),
    ));
    clock_a.set_playing(true);
    clock_b.set_playing(true);
    let cancel_a = Arc::new(AtomicBool::new(false));
    let cancel_b = Arc::new(AtomicBool::new(false));
    h.owner.publish_app_conditions(
        policy(),
        &[Kind::Thumbnail],
        vec![
            PlaybackSource::new(&clock_a, &cancel_a),
            PlaybackSource::new(&clock_b, &cancel_b),
        ],
    );
    h.start();
    h.waiting(|r| *r == WaitReason::App(AppReason::Playback));
    clock_a.set_playing(false);
    assert!(clock_b.is_playing());
    assert!(h.events.try_recv().is_err());
    clock_b.set_playing(false);
    h.reset();
    h.search(0).send(Ok(Search::Exhausted)).unwrap();
    h.waiting(|r| *r == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn worker_settings_update_keeps_cursor_unless_target_changed() {
    let mut h = Harness::new(false);
    h.start();
    h.reset();
    let create = h.create(0);
    h.owner
        .update_settings(policy(), &[Kind::Thumbnail], &[], || {});
    create.send(Ok(CreateOutcome::Created)).unwrap();
    let search = h.search(1);
    h.owner
        .update_settings(policy(), &[Kind::Thumbnail], Kind::PRIORITY, || {});
    search.send(Ok(Search::Exhausted)).unwrap();
    h.reset();
    h.search(0).send(Ok(Search::Exhausted)).unwrap();
    h.waiting(|r| *r == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn disabled_settings_change_runs_only_bookkeeping_and_keeps_waiting() {
    let mut h = Harness::new(false);
    h.start();
    h.reset();
    h.search(0).send(Ok(Search::Exhausted)).unwrap();
    h.waiting(|r| *r == WaitReason::NoRemaining);
    let mut disabled = policy();
    disabled.enabled = false;
    h.owner
        .update_settings(disabled, &[Kind::Thumbnail], Kind::PRIORITY, || {});
    h.reset();
    h.waiting(|r| *r == WaitReason::Disabled);
    assert!(h.events.try_recv().is_err());
    h.finish();
}

#[derive(Debug)]
enum MultiEvent {
    Search(Kind, Sender<Result<Search<()>, Failure>>),
    Create(Kind, Sender<Result<CreateOutcome, Failure>>),
    Release(Sender<Result<(), Failure>>),
    Exited,
}

struct MultiWork {
    events: Sender<MultiEvent>,
    plan_log: Arc<Mutex<Vec<PlanChange>>>,
    retained: bool,
    bookkeeping_failure: Option<(bool, Failure)>,
    gpu: Option<super::super::gpu::GpuGate>,
    missing_model: bool,
}

impl Work for MultiWork {
    type Candidate = ();
    fn preparation(&self, kind: Kind) -> Option<Preparation> {
        Some(if kind.is_ai() && self.missing_model {
            Preparation::Unavailable(PreparationProblem::ModelMissing)
        } else {
            Preparation::Ready
        })
    }
    fn gpu_condition(
        &mut self,
        now: Instant,
        _: Kind,
        retained: Option<Kind>,
        active: KindSet,
        _: &GpuWait,
    ) -> GpuWait {
        self.gpu.as_mut().map_or_else(GpuWait::default, |gpu| {
            gpu.check_for(now, retained, false, active, None)
        })
    }
    fn interrupt_gpu(&mut self) {
        if let Some(gpu) = &mut self.gpu {
            gpu.interrupt();
        }
    }
    fn observe(&mut self, _: &Policy, now: Instant) -> Observation {
        Observation {
            idle_until: now,
            power: Power::Ac,
            drive_problem: None,
        }
    }
    fn load_bookkeeping(&mut self, _: &IdlePrepareDb) -> Result<(), Failure> {
        if let Some((true, failure)) = &self.bookkeeping_failure {
            return Err(failure.clone());
        }
        Ok(())
    }
    fn reset_plan(&mut self, kinds: KindSet, _: &mut IdlePrepareDb) -> Result<(), Failure> {
        assert!(!self.retained);

        self.plan_log
            .lock()
            .unwrap()
            .push(PlanChange::review(kinds));
        if let Some((false, failure)) = &self.bookkeeping_failure {
            return Err(failure.clone());
        }
        Ok(())
    }
    fn forget_models(&mut self, kinds: KindSet) {
        if kinds.contains(Kind::AutoTag) {
            self.missing_model = false;
        }
    }
    fn discard_checks(&mut self) {
        assert!(!self.retained);
        self.plan_log.lock().unwrap().push(PlanChange::RECHECK);
    }
    fn find_step(&mut self, kind: Kind, _: &mut IdlePrepareDb) -> Result<Search<()>, Failure> {
        let (tx, rx) = channel();
        self.events.send(MultiEvent::Search(kind, tx)).unwrap();
        rx.recv_timeout(LIMIT).unwrap()
    }
    fn create(
        &mut self,
        kind: Kind,
        _: (),
        _cancel: &Admission,
        _: &mut IdlePrepareDb,
    ) -> Result<CreateOutcome, Failure> {
        let (tx, rx) = channel();
        self.retained = kind.is_ai();
        self.events.send(MultiEvent::Create(kind, tx)).unwrap();
        let result = rx.recv_timeout(LIMIT).unwrap();
        if matches!(result, Ok(CreateOutcome::ModelMissing)) {
            self.retained = false;
            self.missing_model = true;
        }
        result
    }
    fn has_resources(&self) -> bool {
        self.retained
    }
    fn release_resources(&mut self) -> Result<(), Failure> {
        // Take ownership out before a possible failure or panic.
        assert!(std::mem::take(&mut self.retained));
        let (tx, rx) = channel();
        self.events.send(MultiEvent::Release(tx)).unwrap();
        rx.recv_timeout(LIMIT).unwrap()
    }
}

impl Drop for MultiWork {
    fn drop(&mut self) {
        let _ = self.events.send(MultiEvent::Exited);
    }
}

struct MultiHarness {
    owner: IdlePrepareOwner,
    clock: Arc<FakeClock>,
    events: Receiver<MultiEvent>,
    plan_log: Arc<Mutex<Vec<PlanChange>>>,
    deadlines: Receiver<Instant>,
    _dir: tempfile::TempDir,
}

impl MultiHarness {
    fn new(targets: &[Kind], automatic_deadlines: bool) -> Self {
        Self::with_bookkeeping_failure(targets, automatic_deadlines, None)
    }
    fn with_bookkeeping_failure(
        targets: &[Kind],
        automatic_deadlines: bool,
        bookkeeping_failure: Option<(bool, Failure)>,
    ) -> Self {
        Self::with_options(
            policy(),
            targets,
            automatic_deadlines,
            bookkeeping_failure,
            None,
        )
    }
    fn with_options(
        initial_policy: Policy,
        targets: &[Kind],
        automatic_deadlines: bool,
        bookkeeping_failure: Option<(bool, Failure)>,
        gpu: Option<super::super::gpu::GpuGate>,
    ) -> Self {
        let now = Instant::now();
        let (deadline_tx, deadlines) = channel();
        let clock = Arc::new(FakeClock {
            now: Mutex::new(now),
            automatic_deadlines,
            deadlines: deadline_tx,
        });
        let owner = IdlePrepareOwner::with_clock(initial_policy, targets, clock.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, events) = channel();
        let plan_log = Arc::new(Mutex::new(Vec::new()));
        owner
            .start(
                MultiWork {
                    events: tx,
                    plan_log: plan_log.clone(),
                    retained: false,
                    bookkeeping_failure,
                    gpu,
                    missing_model: false,
                },
                dir.path().to_path_buf(),
            )
            .unwrap();
        Self {
            owner,
            clock,
            events,
            plan_log,
            deadlines,
            _dir: dir,
        }
    }

    fn event(&self) -> MultiEvent {
        self.events.recv_timeout(LIMIT).expect("worker event")
    }
    fn search(&self, expected: Kind) -> Sender<Result<Search<()>, Failure>> {
        let MultiEvent::Search(kind, reply) = self.event() else {
            panic!("expected search")
        };
        assert_eq!(kind, expected);
        reply
    }
    fn create(&self, expected: Kind) -> Sender<Result<CreateOutcome, Failure>> {
        self.search(expected).send(Ok(Search::Found(()))).unwrap();
        let MultiEvent::Create(kind, reply) = self.event() else {
            panic!("expected create")
        };
        assert_eq!(kind, expected);
        reply
    }
    fn release(&self) -> Sender<Result<(), Failure>> {
        let MultiEvent::Release(reply) = self.event() else {
            panic!("expected release")
        };
        reply
    }
    fn wait(&self, reason: impl Fn(&WaitReason) -> bool) {
        self.owner.wait_for_status_for_test(
            |status| matches!(status, Status::Waiting { reason: r, .. } if reason(r)),
        );
    }
    fn finish(&self) {
        self.owner.stop();
        assert!(matches!(self.event(), MultiEvent::Exited));
        self.owner
            .wait_for_status_for_test(|status| *status == Status::Stopped);
    }
}

#[test]
fn plan_changes_union_without_losing_settings_or_notifications() {
    let thumbnail = KindSet::one(Kind::Thumbnail);
    let tag = KindSet::one(Kind::AutoTag);
    let changes = [
        PlanChange::NONE,
        PlanChange::ARRIVED,
        PlanChange::RECHECK,
        PlanChange::review(tag),
        PlanChange::model_change(tag),
        PlanChange::settings(thumbnail),
        PlanChange::settings(tag),
        PlanChange::RESET,
        PlanChange::RETRY_SKIPPED,
    ];
    for first in changes {
        for second in changes {
            let union = first.merge(second);
            assert_eq!(union, second.merge(first));
            assert_eq!(union.merge(union), union);
            for third in changes {
                assert_eq!(union.merge(third), first.merge(second.merge(third)));
            }
            for kind in union.settings.iter() {
                assert!(union.reviews.contains(kind));
            }
        }
    }
    for reverse in [false, true] {
        let disabled = Policy::default();
        let owner = IdlePrepareOwner::new(disabled.clone(), TWO_KINDS);
        let hold = owner.hold();
        let change_settings =
            || owner.update_settings(disabled.clone(), TWO_KINDS, &[Kind::Thumbnail], || {});
        let review_model = || owner.model_changed(tag);
        if reverse {
            review_model();
            change_settings();
        } else {
            change_settings();
            review_model();
        }
        owner.inventory_waker()();
        owner.retry_skipped();
        drop(hold);
        let pending = owner.shared.state.lock().unwrap().pending;
        assert_eq!(
            pending,
            PlanChange {
                reviews: KindSet::all(),
                settings: thumbnail,
                models: tag,
                arrived: true,
                recheck: true,
                retry: true
            }
        );
        assert!(pending.requires_bookkeeping());
        assert!(pending.discards_checks());
    }
}

#[test]
fn auto_tag_reset_preserves_exhausted_thumbnail_and_consumes_prior_recheck() {
    let h = MultiHarness::new(TWO_KINDS, false);
    h.search(Kind::Thumbnail)
        .send(Ok(Search::Exhausted))
        .unwrap();
    h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
    h.wait(|r| *r == WaitReason::NoRemaining);
    drop(h.owner.hold());
    assert_eq!(
        h.owner.shared.state.lock().unwrap().pending,
        PlanChange::RECHECK
    );

    h.owner.invalidate_kinds(KindSet::one(Kind::AutoTag));
    let search = h.search(Kind::AutoTag);
    {
        let state = h.owner.shared.state.lock().unwrap();
        assert_eq!(state.kinds[0].remaining, Remaining::None);
        assert_eq!(state.kinds[1].remaining, Remaining::Yes);
    }
    assert_eq!(
        *h.plan_log.lock().unwrap(),
        [
            PlanChange::RESET,
            PlanChange::RECHECK,
            PlanChange::review(KindSet::one(Kind::AutoTag))
        ]
    );
    search.send(Ok(Search::Exhausted)).unwrap();
    h.wait(|r| *r == WaitReason::NoRemaining);
    assert!(h.events.try_recv().is_err());
    h.finish();
}

#[test]
fn auto_tag_reset_yields_to_full_settings_and_retry_in_both_orders() {
    for stronger in [
        PlanChange::RESET,
        PlanChange::settings(KindSet::all()),
        PlanChange::RETRY_SKIPPED,
    ] {
        for auto_first in [false, true] {
            let h = MultiHarness::new(TWO_KINDS, false);
            h.search(Kind::Thumbnail)
                .send(Ok(Search::Exhausted))
                .unwrap();
            h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
            h.wait(|r| *r == WaitReason::NoRemaining);
            let hold = h.owner.hold();
            let full = || {
                if stronger == PlanChange::RESET {
                    h.owner.invalidate_plan();
                } else if stronger.retry {
                    h.owner.retry_skipped();
                } else {
                    h.owner
                        .update_settings(policy(), TWO_KINDS, Kind::PRIORITY, || {});
                }
            };
            if auto_first {
                hold.invalidate_kinds(KindSet::one(Kind::AutoTag));
                full();
            } else {
                full();
                hold.invalidate_kinds(KindSet::one(Kind::AutoTag));
            }
            assert_eq!(h.owner.shared.state.lock().unwrap().pending, stronger);
            drop(hold);
            h.search(Kind::Thumbnail)
                .send(Ok(Search::Exhausted))
                .unwrap();
            h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
            h.wait(|r| *r == WaitReason::NoRemaining);
            assert_eq!(
                *h.plan_log.lock().unwrap(),
                [PlanChange::RESET, PlanChange::RESET]
            );
            h.finish();
        }
    }
}

#[test]
fn auto_tag_reset_does_not_revive_failed_kind() {
    let h = MultiHarness::new(TWO_KINDS, false);
    h.search(Kind::Thumbnail)
        .send(Ok(Search::Exhausted))
        .unwrap();
    let failure = Failure::Work("fictional tag failure".into());
    h.search(Kind::AutoTag).send(Err(failure.clone())).unwrap();
    h.wait(|r| {
        matches!(
            r,
            WaitReason::Failed {
                kind: Kind::AutoTag,
                ..
            }
        )
    });
    h.owner.invalidate_kinds(KindSet::one(Kind::AutoTag));
    {
        let state = h.owner.shared.state.lock().unwrap();
        assert_eq!(state.kinds[0].remaining, Remaining::None);
        assert_eq!(state.kinds[1].remaining, Remaining::Failed(failure));
    }
    assert!(h.events.try_recv().is_err());
    h.finish();
}

#[test]
fn model_missing_inventory_reviews_without_creating_and_thumbnail_still_runs() {
    let h = MultiHarness::new(TWO_KINDS, false);
    h.search(Kind::Thumbnail)
        .send(Ok(Search::Exhausted))
        .unwrap();
    h.create(Kind::AutoTag)
        .send(Ok(CreateOutcome::ModelMissing))
        .unwrap();
    h.wait(|reason| {
        *reason
            == WaitReason::Unavailable {
                kind: Kind::AutoTag,
                reason: crate::idle_prepare::decision::PreparationProblem::ModelMissing,
            }
    });
    h.owner.inventory_waker()();
    h.search(Kind::Thumbnail)
        .send(Ok(Search::Exhausted))
        .unwrap();
    h.search(Kind::AutoTag).send(Ok(Search::Found(()))).unwrap();
    h.wait(|reason| {
        *reason
            == WaitReason::Unavailable {
                kind: Kind::AutoTag,
                reason: crate::idle_prepare::decision::PreparationProblem::ModelMissing,
            }
    });
    assert!(h.events.try_recv().is_err());
    h.owner.model_changed(KindSet::one(Kind::AutoTag));
    h.create(Kind::AutoTag)
        .send(Ok(CreateOutcome::Created))
        .unwrap();
    h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
    h.release().send(Ok(())).unwrap();
    h.wait(|reason| *reason == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn settings_reset_only_changed_kind_and_merge_both_orders() {
    for kinds in [&[Kind::Thumbnail][..], &[Kind::AutoTag][..], Kind::PRIORITY] {
        let h = MultiHarness::new(TWO_KINDS, false);
        h.search(Kind::Thumbnail)
            .send(Ok(Search::Exhausted))
            .unwrap();
        h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
        h.wait(|reason| *reason == WaitReason::NoRemaining);
        h.owner.update_settings(policy(), TWO_KINDS, kinds, || {});
        for &kind in kinds.iter().filter(|kind| TWO_KINDS.contains(kind)) {
            h.search(kind).send(Ok(Search::Exhausted)).unwrap();
        }
        h.wait(|reason| *reason == WaitReason::NoRemaining);
        let expected = match kinds {
            [Kind::Thumbnail] => vec![
                PlanChange::RESET,
                PlanChange::RECHECK,
                PlanChange::review(KindSet::one(Kind::Thumbnail)),
            ],
            [Kind::AutoTag] => vec![
                PlanChange::RESET,
                PlanChange::RECHECK,
                PlanChange::review(KindSet::one(Kind::AutoTag)),
            ],
            _ => vec![PlanChange::RESET, PlanChange::RESET],
        };
        assert_eq!(*h.plan_log.lock().unwrap(), expected);
        h.finish();
    }
    let thumb = KindSet::one(Kind::Thumbnail);
    let tag = KindSet::one(Kind::AutoTag);
    for (first, second) in [
        (PlanChange::settings(thumb), PlanChange::settings(tag)),
        (PlanChange::settings(thumb), PlanChange::review(tag)),
    ] {
        let expected = PlanChange {
            reviews: thumb.union(tag),
            settings: first.settings.union(second.settings),
            ..PlanChange::NONE
        };
        assert_eq!(first.merge(second), expected);
        assert_eq!(second.merge(first), expected);
    }
}

#[test]
fn disabling_auto_tag_drops_candidate_without_creating() {
    let h = MultiHarness::new(TWO_KINDS, false);
    h.search(Kind::Thumbnail)
        .send(Ok(Search::Exhausted))
        .unwrap();
    let search = h.search(Kind::AutoTag);
    h.owner
        .update_settings(policy(), &[Kind::Thumbnail], &[Kind::AutoTag], || {});
    search.send(Ok(Search::Found(()))).unwrap();
    h.wait(|reason| *reason == WaitReason::NoRemaining);
    assert!(h.events.try_recv().is_err());
    assert_eq!(
        *h.plan_log.lock().unwrap(),
        [
            PlanChange::RESET,
            PlanChange::RECHECK,
            PlanChange::review(KindSet::one(Kind::AutoTag))
        ]
    );
    h.finish();
}

#[test]
fn gpu_policy_disabled_never_reads_counters() {
    use super::super::gpu::{Counters, GpuGate, Sample};
    struct Forbidden;
    impl Counters for Forbidden {
        fn sample(&mut self, _: Option<&crate::ai::vlm_worker::Adapter>) -> Sample {
            panic!("GPU counter must remain unused")
        }
    }
    let h = MultiHarness::with_options(
        Policy {
            wait_for_gpu: false,
            ..policy()
        },
        &[Kind::AutoTag],
        false,
        None,
        Some(GpuGate::new(Box::new(Forbidden))),
    );
    h.create(Kind::AutoTag)
        .send(Ok(CreateOutcome::Created))
        .unwrap();
    h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
    h.release().send(Ok(())).unwrap();
    h.wait(|reason| *reason == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn kind_priority_is_reselected_after_512_creates_without_releasing_between_items() {
    // Target input order does not determine scheduling priority.
    let h = MultiHarness::new(&[Kind::AutoTag, Kind::Thumbnail], false);
    h.search(Kind::Thumbnail)
        .send(Ok(Search::Exhausted))
        .unwrap();
    let first = h.create(Kind::AutoTag);
    // Higher priority work becomes available while the lower kind is active.
    h.owner.inventory_waker()();
    first.send(Ok(CreateOutcome::Created)).unwrap();
    for _ in 1..512 {
        h.create(Kind::AutoTag)
            .send(Ok(CreateOutcome::Created))
            .unwrap();
    }
    h.release().send(Ok(())).unwrap();
    h.search(Kind::Thumbnail)
        .send(Ok(Search::Exhausted))
        .unwrap();
    h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
    h.wait(|r| *r == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn kind_work_failure_is_local_but_shared_database_failure_stops_both() {
    for shared in [false, true] {
        let h = MultiHarness::new(TWO_KINDS, false);
        let failure = if shared {
            Failure::Database("fictional DB".into())
        } else {
            Failure::Work("fictional creation".into())
        };
        h.create(Kind::Thumbnail)
            .send(Err(failure.clone()))
            .unwrap();
        if !shared {
            h.create(Kind::AutoTag)
                .send(Ok(CreateOutcome::Created))
                .unwrap();
            h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
            h.release().send(Ok(())).unwrap();
        }
        h.wait(|r| {
            matches!(
                r,
                WaitReason::Failed {
                    kind: Kind::Thumbnail,
                    ..
                }
            )
        });
        let state = h.owner.shared.state.lock().unwrap();
        assert_eq!(state.kinds[0].remaining, Remaining::Failed(failure.clone()));
        assert_eq!(
            state.kinds[1].remaining,
            if shared {
                Remaining::Failed(failure)
            } else {
                Remaining::None
            }
        );
        drop(state);
        if !shared {
            h.owner.inventory_waker()();
            h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
            h.wait(|r| {
                matches!(
                    r,
                    WaitReason::Failed {
                        kind: Kind::Thumbnail,
                        ..
                    }
                )
            });
            h.owner.invalidate_plan();
            h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
            h.wait(|r| {
                matches!(
                    r,
                    WaitReason::Failed {
                        kind: Kind::Thumbnail,
                        ..
                    }
                )
            });
        }
        h.finish();
    }
}

#[test]
fn missing_source_drive_is_local_and_deadline_reenables_all_missing_kinds() {
    let h = MultiHarness::new(TWO_KINDS, true);
    h.search(Kind::Thumbnail)
        .send(Ok(Search::MissingDrive("Q:/".into())))
        .unwrap();
    h.create(Kind::AutoTag)
        .send(Ok(CreateOutcome::Created))
        .unwrap();
    h.search(Kind::AutoTag)
        .send(Ok(Search::MissingDrive("R:/".into())))
        .unwrap();
    h.release().send(Ok(())).unwrap();
    h.deadlines.recv_timeout(LIMIT).unwrap();
    h.search(Kind::Thumbnail)
        .send(Ok(Search::Exhausted))
        .unwrap();
    h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
    h.wait(|r| *r == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn hold_waits_for_resource_release_and_notifies_once_even_on_failure_or_panic() {
    for mode in ["ok", "error", "panic"] {
        let h = MultiHarness::new(&[Kind::AutoTag], false);
        let create = h.create(Kind::AutoTag);
        let hold = h.owner.hold();
        let (tx, rx) = channel();
        hold.notify_when_quiet(move || tx.send(()).unwrap());
        create.send(Ok(CreateOutcome::Created)).unwrap();
        let release = h.release();
        assert!(!hold.is_quiet());
        assert!(rx.try_recv().is_err());
        match mode {
            "ok" => release.send(Ok(())).unwrap(),
            "error" => release
                .send(Err(Failure::Work("fictional release failure".into())))
                .unwrap(),
            // Disconnection makes the fake release panic after relinquishing ownership.
            "panic" => drop(release),
            _ => unreachable!(),
        }
        rx.recv_timeout(LIMIT).unwrap();
        assert!(hold.is_quiet());
        assert!(rx.try_recv().is_err());
        if mode != "ok" {
            h.wait(|r| {
                matches!(
                    r,
                    WaitReason::Failed {
                        kind: Kind::AutoTag,
                        ..
                    }
                )
            });
            drop(hold);
        } else {
            h.wait(|r| *r == WaitReason::Held);
            drop(hold);
            h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
            h.wait(|r| *r == WaitReason::NoRemaining);
        }
        h.finish();
    }
}

#[test]
fn retained_resources_are_released_before_waiting_or_bookkeeping() {
    for mode in ["condition", "exhausted", "settings"] {
        let h = MultiHarness::new(&[Kind::AutoTag], false);
        let create = h.create(Kind::AutoTag);
        if mode != "exhausted" {
            let mut blocked = policy();
            blocked.app_reasons.insert(AppReason::Playback);
            if mode == "settings" {
                h.owner
                    .update_settings(blocked, &[Kind::AutoTag], Kind::PRIORITY, || {});
            } else {
                h.owner.set_policy(blocked, &[Kind::AutoTag]);
            }
        }
        create.send(Ok(CreateOutcome::Created)).unwrap();
        if mode == "exhausted" {
            h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
        }
        h.release().send(Ok(())).unwrap();
        if mode == "exhausted" {
            h.wait(|r| *r == WaitReason::NoRemaining);
        } else {
            h.wait(|r| *r == WaitReason::App(AppReason::Playback));
        }
        h.finish();
    }
}

#[test]
fn stop_does_not_wait_for_retained_resource_or_start_release_unit() {
    let h = MultiHarness::new(&[Kind::AutoTag], false);
    let create = h.create(Kind::AutoTag);
    h.owner.stop();
    assert_eq!(h.owner.status(), Status::Stopping(Kind::AutoTag));
    create.send(Ok(CreateOutcome::Created)).unwrap();
    assert!(matches!(h.event(), MultiEvent::Exited));
    h.owner
        .wait_for_status_for_test(|status| *status == Status::Stopped);
}

#[test]
fn all_kinds_stop_on_initial_or_reset_bookkeeping_failure() {
    for initialization in [true, false] {
        let failure = Failure::Work("fictional bookkeeping failure".into());
        let h = MultiHarness::with_bookkeeping_failure(
            TWO_KINDS,
            false,
            Some((initialization, failure.clone())),
        );
        h.wait(|r| {
            matches!(
                r,
                WaitReason::Failed {
                    kind: Kind::Thumbnail,
                    ..
                }
            )
        });
        let state = h.owner.shared.state.lock().unwrap();
        assert!(
            state
                .kinds
                .iter()
                .all(|kind| kind.remaining == Remaining::Failed(failure.clone()))
        );
        drop(state);
        h.finish();
    }
}

#[test]
fn gpu_checks_wait_for_other_conditions_and_new_thumbnail_preempts_gpu_wait() {
    use super::super::gpu::{Counters, GpuGate, Sample};
    use std::sync::atomic::AtomicUsize;
    struct Busy(Arc<AtomicUsize>);
    impl Counters for Busy {
        fn sample(&mut self, _: Option<&crate::ai::vlm_worker::Adapter>) -> Sample {
            self.0.fetch_add(1, Ordering::SeqCst);
            Sample::Valid {
                video_decode_busy: false,
                utilization: 99.0,
                memory: crate::idle_prepare::gpu::MemoryByKind::auto_tag(u64::MAX),
            }
        }
    }
    let reads = Arc::new(AtomicUsize::new(0));
    let mut blocked = policy();
    blocked.app_reasons.insert(AppReason::Playback);
    let h = MultiHarness::with_options(
        blocked,
        TWO_KINDS,
        false,
        None,
        Some(GpuGate::new(Box::new(Busy(reads.clone())))),
    );
    h.wait(|r| *r == WaitReason::App(AppReason::Playback));
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    h.owner.set_policy(policy(), TWO_KINDS);
    let thumb = h.search(Kind::Thumbnail);
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    thumb.send(Ok(Search::Exhausted)).unwrap();
    // Count/search units run even while the GPU is busy. The first sample
    // belongs to the actual candidate, never the traversal that found it.
    h.search(Kind::AutoTag).send(Ok(Search::More)).unwrap();
    let tag = h.search(Kind::AutoTag);
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    tag.send(Ok(Search::Found(()))).unwrap();
    h.wait(|r| *r == WaitReason::GpuBusy);
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    h.owner.inventory_waker()();
    h.search(Kind::Thumbnail)
        .send(Ok(Search::Exhausted))
        .unwrap();
    // The inventory notification invalidates the previous candidate.
    h.search(Kind::AutoTag).send(Ok(Search::Found(()))).unwrap();
    h.wait(|r| *r == WaitReason::GpuBusy);
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    // Disabling the condition must also bypass a previously cached GPU wait.
    h.owner.set_policy(
        Policy {
            wait_for_gpu: false,
            ..policy()
        },
        TWO_KINDS,
    );
    let MultiEvent::Create(Kind::AutoTag, reply) = h.event() else {
        panic!("expected creation with GPU condition disabled");
    };
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    reply.send(Ok(CreateOutcome::Created)).unwrap();
    h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
    h.release().send(Ok(())).unwrap();
    h.wait(|r| *r == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn gpu_candidate_survives_warmup_and_running_model_releases_before_next_search() {
    use super::super::gpu::{Counters, GpuGate, Sample};
    use std::collections::VecDeque;
    use std::sync::atomic::AtomicUsize;

    struct Samples(VecDeque<f64>, Arc<AtomicUsize>);
    impl Counters for Samples {
        fn sample(&mut self, _: Option<&crate::ai::vlm_worker::Adapter>) -> Sample {
            self.1.fetch_add(1, Ordering::SeqCst);
            Sample::Valid {
                video_decode_busy: false,
                utilization: self.0.pop_front().expect("unexpected GPU sample"),
                memory: crate::idle_prepare::gpu::MemoryByKind::auto_tag(u64::MAX),
            }
        }
    }
    let reads = Arc::new(AtomicUsize::new(0));
    let h = MultiHarness::with_options(
        policy(),
        &[Kind::AutoTag],
        false,
        None,
        Some(GpuGate::new(Box::new(Samples(
            VecDeque::from([1.0, 2.0, 30.0]),
            reads.clone(),
        )))),
    );
    h.search(Kind::AutoTag).send(Ok(Search::Found(()))).unwrap();
    h.wait(|r| *r == WaitReason::GpuMeasuring);
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    let deadline = h.deadlines.recv_timeout(LIMIT).unwrap();
    *h.clock.now.lock().unwrap() = deadline;
    h.owner.condition_waker()();
    // The same candidate is admitted on the second valid sample without a search.
    let MultiEvent::Create(Kind::AutoTag, reply) = h.event() else {
        panic!("expected the retained candidate to start")
    };
    assert_eq!(reads.load(Ordering::SeqCst), 2);
    *h.clock.now.lock().unwrap() += Duration::from_secs(5);
    reply.send(Ok(CreateOutcome::Created)).unwrap();
    // Release the busy model before the next database-only search.
    h.release().send(Ok(())).unwrap();
    h.search(Kind::AutoTag).send(Ok(Search::Found(()))).unwrap();
    h.wait(|r| *r == WaitReason::GpuBusy);
    assert_eq!(reads.load(Ordering::SeqCst), 3);
    assert!(h.events.try_recv().is_err());
    h.finish();
}

#[test]
fn gpu_transient_failure_releases_running_model_and_resumes_after_two_low_samples() {
    use super::super::gpu::{CounterFailure, Counters, FailureSite, GpuGate, MemoryByKind, Sample};
    use std::collections::VecDeque;
    use std::sync::atomic::AtomicUsize;

    struct Samples(VecDeque<Sample>, Arc<AtomicUsize>);
    impl Counters for Samples {
        fn sample(&mut self, _: Option<&crate::ai::vlm_worker::Adapter>) -> Sample {
            self.1.fetch_add(1, Ordering::SeqCst);
            self.0.pop_front().expect("unexpected GPU sample")
        }
    }
    let low = Sample::Valid {
        utilization: 1.0,
        video_decode_busy: false,
        memory: MemoryByKind::auto_tag(u64::MAX),
    };
    let failure = Sample::Unavailable(CounterFailure {
        site: FailureSite::Collect,
        code: 1,
    });
    let reads = Arc::new(AtomicUsize::new(0));
    let h = MultiHarness::with_options(
        policy(),
        &[Kind::AutoTag],
        false,
        None,
        Some(GpuGate::new(Box::new(Samples(
            VecDeque::from([low, low, failure, low, low]),
            reads.clone(),
        )))),
    );
    let interval = Duration::from_secs(5);
    let start = *h.clock.now.lock().unwrap();
    let advance = |deadline| {
        while h.deadlines.recv_timeout(LIMIT).unwrap() != deadline {}
        *h.clock.now.lock().unwrap() = deadline;
        h.owner.condition_waker()();
    };
    h.search(Kind::AutoTag).send(Ok(Search::Found(()))).unwrap();
    h.wait(|r| *r == WaitReason::GpuMeasuring);
    advance(start + interval);
    let MultiEvent::Create(Kind::AutoTag, reply) = h.event() else {
        panic!("expected initial creation")
    };
    assert_eq!(reads.load(Ordering::SeqCst), 2);
    *h.clock.now.lock().unwrap() = start + interval * 2;
    reply.send(Ok(CreateOutcome::Created)).unwrap();
    h.release().send(Ok(())).unwrap();
    assert_eq!(reads.load(Ordering::SeqCst), 3);
    h.search(Kind::AutoTag).send(Ok(Search::Found(()))).unwrap();
    h.wait(|r| *r == WaitReason::GpuMeasuring);
    advance(start + interval * 3);
    // A single successful sample must still leave the model released.
    advance(start + interval * 4);
    let MultiEvent::Create(Kind::AutoTag, reply) = h.event() else {
        panic!("expected creation after two valid low samples")
    };
    assert_eq!(reads.load(Ordering::SeqCst), 5);
    reply.send(Ok(CreateOutcome::Created)).unwrap();
    h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
    h.release().send(Ok(())).unwrap();
    h.wait(|r| *r == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn gpu_inventory_notices_preserve_consecutive_low_samples() {
    use super::super::gpu::{Counters, GpuGate, Sample};
    use std::sync::atomic::AtomicUsize;
    struct Low(Arc<AtomicUsize>);
    impl Counters for Low {
        fn sample(&mut self, _: Option<&crate::ai::vlm_worker::Adapter>) -> Sample {
            self.0.fetch_add(1, Ordering::SeqCst);
            Sample::Valid {
                utilization: 1.0,
                video_decode_busy: false,
                memory: crate::idle_prepare::gpu::MemoryByKind::auto_tag(u64::MAX),
            }
        }
    }
    for interrupt in ["inventory", "hold", "settings", "operation"] {
        let reads = Arc::new(AtomicUsize::new(0));
        let h = MultiHarness::with_options(
            policy(),
            &[Kind::AutoTag],
            false,
            None,
            Some(GpuGate::new(Box::new(Low(reads.clone())))),
        );
        h.search(Kind::AutoTag).send(Ok(Search::Found(()))).unwrap();
        h.wait(|r| *r == WaitReason::GpuMeasuring);
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        match interrupt {
            "inventory" => {
                for _ in 0..2 {
                    h.owner.inventory_waker()();
                    h.search(Kind::AutoTag).send(Ok(Search::Found(()))).unwrap();
                    h.wait(|r| *r == WaitReason::GpuMeasuring);
                }
            }
            "hold" => {
                let hold = h.owner.hold();
                h.wait(|r| *r == WaitReason::Held);
                drop(hold);
                h.search(Kind::AutoTag).send(Ok(Search::Found(()))).unwrap();
                h.wait(|r| *r == WaitReason::GpuMeasuring);
            }
            "settings" => {
                h.owner
                    .update_settings(policy(), &[Kind::AutoTag], &[Kind::AutoTag], || {});
                h.search(Kind::AutoTag).send(Ok(Search::Found(()))).unwrap();
                h.wait(|r| *r == WaitReason::GpuMeasuring);
            }
            _ => {
                let mut blocked = policy();
                blocked.app_reasons.insert(AppReason::Playback);
                h.owner.set_policy(blocked, &[Kind::AutoTag]);
                h.wait(|r| *r == WaitReason::App(AppReason::Playback));
                h.owner.set_policy(policy(), &[Kind::AutoTag]);
                h.wait(|r| *r == WaitReason::GpuMeasuring);
            }
        }
        *h.clock.now.lock().unwrap() += Duration::from_secs(5);
        h.owner.condition_waker()();
        if interrupt != "inventory" {
            // Wait for the actual second sample, then advance another interval.
            // The fake clock's deadline message is sent only at wait_timeout.
            let second = *h.clock.now.lock().unwrap() + Duration::from_secs(5);
            loop {
                if h.deadlines.recv_timeout(LIMIT).unwrap() == second {
                    break;
                }
            }
            assert_eq!(reads.load(Ordering::SeqCst), 2);
            *h.clock.now.lock().unwrap() = second;
            h.owner.condition_waker()();
        }
        let MultiEvent::Create(Kind::AutoTag, reply) = h.event() else {
            panic!("expected creation after low samples")
        };
        assert_eq!(
            reads.load(Ordering::SeqCst),
            if interrupt == "inventory" { 2 } else { 3 }
        );
        reply.send(Ok(CreateOutcome::Created)).unwrap();
        h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
        h.release().send(Ok(())).unwrap();
        h.wait(|r| *r == WaitReason::NoRemaining);
        h.finish();
    }
}

#[test]
fn gpu_low_samples_survive_thumbnail_searches_and_short_creates() {
    use super::super::gpu::{Counters, GpuGate, Sample};
    use std::sync::atomic::AtomicUsize;
    struct Low(Arc<AtomicUsize>);
    impl Counters for Low {
        fn sample(&mut self, _: Option<&crate::ai::vlm_worker::Adapter>) -> Sample {
            self.0.fetch_add(1, Ordering::SeqCst);
            Sample::Valid {
                utilization: 1.0,
                video_decode_busy: false,
                memory: crate::idle_prepare::gpu::MemoryByKind::auto_tag(u64::MAX),
            }
        }
    }
    // Searches on repeated notifications, a short create, and a create
    // that spans more than one condition interval.
    for gap in [
        None,
        Some(CONDITION_INTERVAL),
        Some(CONDITION_INTERVAL + Duration::from_secs(1)),
    ] {
        let reads = Arc::new(AtomicUsize::new(0));
        let h = MultiHarness::with_options(
            policy(),
            TWO_KINDS,
            false,
            None,
            Some(GpuGate::new(Box::new(Low(reads.clone())))),
        );
        h.search(Kind::Thumbnail)
            .send(Ok(Search::Exhausted))
            .unwrap();
        h.search(Kind::AutoTag).send(Ok(Search::Found(()))).unwrap();
        h.wait(|r| *r == WaitReason::GpuMeasuring);
        for _ in 0..2 {
            h.owner.inventory_waker()();
            h.search(Kind::Thumbnail)
                .send(Ok(Search::Exhausted))
                .unwrap();
            h.search(Kind::AutoTag).send(Ok(Search::Found(()))).unwrap();
            h.wait(|r| *r == WaitReason::GpuMeasuring);
            assert_eq!(reads.load(Ordering::SeqCst), 1);
        }
        h.owner.inventory_waker()();
        if let Some(gap) = gap {
            let reply = h.create(Kind::Thumbnail);
            *h.clock.now.lock().unwrap() += gap;
            reply.send(Ok(CreateOutcome::Created)).unwrap();
        }
        let search = h.search(Kind::Thumbnail);
        if gap.is_none() {
            *h.clock.now.lock().unwrap() += Duration::from_secs(5);
        }
        search.send(Ok(Search::Exhausted)).unwrap();
        h.search(Kind::AutoTag).send(Ok(Search::Found(()))).unwrap();
        let stale = gap.is_some_and(|gap| gap > CONDITION_INTERVAL);
        if stale {
            h.wait(|r| *r == WaitReason::GpuMeasuring);
            assert_eq!(reads.load(Ordering::SeqCst), 2);
            let next = *h.clock.now.lock().unwrap() + Duration::from_secs(5);
            while h.deadlines.recv_timeout(LIMIT).unwrap() != next {}
            *h.clock.now.lock().unwrap() = next;
            h.owner.condition_waker()();
        }
        let MultiEvent::Create(Kind::AutoTag, reply) = h.event() else {
            panic!("expected AI creation after two recent low samples");
        };
        assert_eq!(reads.load(Ordering::SeqCst), if stale { 3 } else { 2 });
        reply.send(Ok(CreateOutcome::Created)).unwrap();
        h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
        h.release().send(Ok(())).unwrap();
        h.wait(|r| *r == WaitReason::NoRemaining);
        h.finish();
    }
}

#[test]
fn gpu_notice_during_sampling_keeps_first_low_confirmation() {
    use super::super::gpu::{Counters, GpuGate, Sample};
    struct Sampling {
        first: Option<(Sender<()>, Receiver<()>)>,
    }
    impl Counters for Sampling {
        fn sample(&mut self, _: Option<&crate::ai::vlm_worker::Adapter>) -> Sample {
            if let Some((entered, resume)) = self.first.take() {
                entered.send(()).unwrap();
                resume.recv_timeout(LIMIT).unwrap();
            }
            Sample::Valid {
                utilization: 1.0,
                video_decode_busy: false,
                memory: crate::idle_prepare::gpu::MemoryByKind::auto_tag(u64::MAX),
            }
        }
    }
    let (entered, sampling) = channel();
    let (unblock, resume) = channel();
    let h = MultiHarness::with_options(
        policy(),
        &[Kind::AutoTag],
        false,
        None,
        Some(GpuGate::new(Box::new(Sampling {
            first: Some((entered, resume)),
        }))),
    );
    h.search(Kind::AutoTag).send(Ok(Search::Found(()))).unwrap();
    sampling.recv_timeout(LIMIT).unwrap();
    h.owner.inventory_waker()();
    unblock.send(()).unwrap();
    h.search(Kind::AutoTag).send(Ok(Search::Found(()))).unwrap();
    h.wait(|r| *r == WaitReason::GpuMeasuring);
    *h.clock.now.lock().unwrap() += Duration::from_secs(5);
    h.owner.condition_waker()();
    let MultiEvent::Create(Kind::AutoTag, reply) = h.event() else {
        panic!("second sample must admit the candidate")
    };
    reply.send(Ok(CreateOutcome::Created)).unwrap();
    h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
    h.release().send(Ok(())).unwrap();
    h.wait(|r| *r == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn worker_observation_and_gpu_panics_release_retained_resources_and_all_holders() {
    struct PanicWork {
        gpu: bool,
        retained: bool,
        entered: Sender<()>,
        resume: Receiver<()>,
        dropped: Sender<()>,
    }
    impl PanicWork {
        fn panic_now(&self) {
            self.entered.send(()).unwrap();
            self.resume.recv_timeout(LIMIT).unwrap();
            panic!("fictional observation failure");
        }
    }
    impl Drop for PanicWork {
        fn drop(&mut self) {
            self.dropped.send(()).unwrap();
        }
    }
    impl Work for PanicWork {
        type Candidate = ();
        fn observe(&mut self, _: &Policy, now: Instant) -> Observation {
            if self.retained && !self.gpu {
                self.panic_now();
            }
            Observation {
                idle_until: now,
                power: Power::Ac,
                drive_problem: None,
            }
        }
        fn gpu_condition(
            &mut self,
            _: Instant,
            _: Kind,
            _: Option<Kind>,
            _: KindSet,
            _: &GpuWait,
        ) -> GpuWait {
            if self.retained && self.gpu {
                self.panic_now();
            }
            GpuWait::default()
        }
        fn has_resources(&self) -> bool {
            self.retained
        }
        fn reset_plan(&mut self, _: KindSet, _: &mut IdlePrepareDb) -> Result<(), Failure> {
            Ok(())
        }
        fn discard_checks(&mut self) {}
        fn find_step(&mut self, _: Kind, _: &mut IdlePrepareDb) -> Result<Search<()>, Failure> {
            Ok(Search::Found(()))
        }
        fn create(
            &mut self,
            _: Kind,
            _: (),
            _cancel: &Admission,
            _: &mut IdlePrepareDb,
        ) -> Result<CreateOutcome, Failure> {
            self.retained = true;
            Ok(CreateOutcome::Created)
        }
    }
    for gpu in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let owner = IdlePrepareOwner::new(policy(), &[Kind::AutoTag]);
        let (entered, arrived) = channel();
        let (unblock, resume) = channel();
        let (dropped, gone) = channel();
        owner
            .start(
                PanicWork {
                    gpu,
                    retained: false,
                    entered,
                    resume,
                    dropped,
                },
                dir.path().to_owned(),
            )
            .unwrap();
        arrived.recv_timeout(LIMIT).unwrap();
        let hold = owner.hold();
        let (wake, quiet) = channel();
        hold.notify_when_quiet(move || {
            wake.send(()).unwrap();
        });
        assert!(!hold.is_quiet());
        unblock.send(()).unwrap();
        quiet.recv_timeout(LIMIT).unwrap();
        gone.try_recv().unwrap();
        assert_eq!(owner.status(), Status::Stopped);
        let late = owner.hold();
        let (wake, quiet) = channel();
        late.notify_when_quiet(move || {
            wake.send(()).unwrap();
        });
        quiet.try_recv().unwrap();
        assert!(late.is_quiet());
    }
}

#[test]
fn caption_gpu_confirmations_survive_thumbnail_and_tag_searches() {
    use super::super::gpu::{Counters, GpuGate, MemoryByKind, Sample};
    use std::sync::atomic::AtomicUsize;
    struct Low(Arc<AtomicUsize>);
    impl Counters for Low {
        fn sample(&mut self, _: Option<&crate::ai::vlm_worker::Adapter>) -> Sample {
            self.0.fetch_add(1, Ordering::SeqCst);
            Sample::Valid {
                utilization: 1.0,
                video_decode_busy: false,
                memory: MemoryByKind::auto_tag(0).with_caption(u64::MAX),
            }
        }
    }
    let reads = Arc::new(AtomicUsize::new(0));
    let h = MultiHarness::with_options(
        policy(),
        Kind::PRIORITY,
        false,
        None,
        Some(GpuGate::new(Box::new(Low(reads.clone())))),
    );
    h.search(Kind::Thumbnail)
        .send(Ok(Search::Exhausted))
        .unwrap();
    h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
    h.search(Kind::Caption).send(Ok(Search::Found(()))).unwrap();
    h.wait(|reason| *reason == WaitReason::GpuMeasuring);
    for _ in 0..2 {
        h.owner.inventory_waker()();
        h.search(Kind::Thumbnail)
            .send(Ok(Search::Exhausted))
            .unwrap();
        h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
        h.search(Kind::Caption).send(Ok(Search::Found(()))).unwrap();
        h.wait(|reason| *reason == WaitReason::GpuMeasuring);
        assert_eq!(reads.load(Ordering::SeqCst), 1);
    }
    *h.clock.now.lock().unwrap() += Duration::from_secs(5);
    h.owner.condition_waker()();
    let MultiEvent::Create(Kind::Caption, reply) = h.event() else {
        panic!("expected caption creation")
    };
    assert_eq!(reads.load(Ordering::SeqCst), 2);
    reply.send(Ok(CreateOutcome::Created)).unwrap();
    h.search(Kind::Caption).send(Ok(Search::Exhausted)).unwrap();
    h.release().send(Ok(())).unwrap();
    h.wait(|reason| *reason == WaitReason::NoRemaining);
    h.finish();
}

#[test]
fn caption_runs_when_auto_tag_has_a_candidate_but_not_enough_memory() {
    use super::super::gpu::{Counters, GpuGate, MemoryByKind, Sample};
    struct Low;
    impl Counters for Low {
        fn sample(&mut self, _: Option<&crate::ai::vlm_worker::Adapter>) -> Sample {
            Sample::Valid {
                utilization: 1.0,
                video_decode_busy: false,
                memory: MemoryByKind::auto_tag(0).with_caption(u64::MAX),
            }
        }
    }
    let h = MultiHarness::with_options(
        policy(),
        Kind::PRIORITY,
        false,
        None,
        Some(GpuGate::new(Box::new(Low))),
    );
    h.search(Kind::Thumbnail)
        .send(Ok(Search::Exhausted))
        .unwrap();
    h.search(Kind::AutoTag).send(Ok(Search::Found(()))).unwrap();
    h.search(Kind::Caption).send(Ok(Search::Found(()))).unwrap();
    h.wait(|reason| *reason == WaitReason::GpuMeasuring);
    for _ in 0..2 {
        let deadline = h.deadlines.recv_timeout(LIMIT).unwrap();
        let mut now = h.clock.now.lock().unwrap();
        assert_eq!(deadline.duration_since(*now), Duration::from_secs(5));
        *now = deadline;
        drop(now);
        h.owner.condition_waker()();
    }
    let MultiEvent::Create(Kind::Caption, reply) = h.event() else {
        panic!("expected caption creation")
    };
    reply.send(Ok(CreateOutcome::Created)).unwrap();
    h.search(Kind::Caption).send(Ok(Search::Exhausted)).unwrap();
    h.release().send(Ok(())).unwrap();
    // The tag still has a candidate, but the memory deadline keeps it asleep.
    h.wait(|reason| *reason == WaitReason::GpuMemory);
    h.finish();
}

#[test]
fn auto_tag_recovers_memory_before_caption_gpu_warmup_finishes() {
    use super::super::gpu::{Counters, GpuGate, MemoryByKind, Sample};
    use std::sync::atomic::AtomicUsize;

    struct Low(Arc<AtomicUsize>);
    impl Counters for Low {
        fn sample(&mut self, _: Option<&crate::ai::vlm_worker::Adapter>) -> Sample {
            let sample = self.0.fetch_add(1, Ordering::SeqCst);
            assert!(sample < 3, "unexpected GPU sample");
            Sample::Valid {
                utilization: 1.0,
                video_decode_busy: false,
                memory: MemoryByKind::auto_tag(if sample == 2 { u64::MAX } else { 0 })
                    .with_caption(u64::MAX),
            }
        }
    }
    let reads = Arc::new(AtomicUsize::new(0));
    let h = MultiHarness::with_options(
        policy(),
        Kind::PRIORITY,
        false,
        None,
        Some(GpuGate::new(Box::new(Low(reads.clone())))),
    );
    h.search(Kind::Thumbnail)
        .send(Ok(Search::Exhausted))
        .unwrap();
    h.search(Kind::AutoTag).send(Ok(Search::Found(()))).unwrap();
    h.search(Kind::Caption).send(Ok(Search::Found(()))).unwrap();
    h.wait(|reason| *reason == WaitReason::GpuMeasuring);
    for _ in 0..2 {
        let deadline = h.deadlines.recv_timeout(LIMIT).unwrap();
        let mut now = h.clock.now.lock().unwrap();
        assert_eq!(deadline.duration_since(*now), Duration::from_secs(5));
        *now = deadline;
        drop(now);
        h.owner.condition_waker()();
    }
    // The previous sample selected Caption for the next GPU check because
    // AutoTag was still blocked by memory. With the new sample both can run.
    let MultiEvent::Create(Kind::AutoTag, reply) = h.event() else {
        panic!("expected the higher-priority auto tag candidate after memory recovery")
    };
    assert_eq!(reads.load(Ordering::SeqCst), 3);
    reply.send(Ok(CreateOutcome::Created)).unwrap();
    h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
    h.release().send(Ok(())).unwrap();
    let MultiEvent::Create(Kind::Caption, reply) = h.event() else {
        panic!("expected the retained caption candidate after tag release")
    };
    reply.send(Ok(CreateOutcome::Created)).unwrap();
    h.search(Kind::Caption).send(Ok(Search::Exhausted)).unwrap();
    h.release().send(Ok(())).unwrap();
    h.wait(|reason| *reason == WaitReason::NoRemaining);
    assert_eq!(reads.load(Ordering::SeqCst), 3);
    h.finish();
}

#[test]
fn gpu_wait_keeps_both_candidates_and_inventory_supersedes_both() {
    use super::super::gpu::{CounterFailure, Counters, FailureSite, GpuGate, MemoryByKind, Sample};
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    struct Samples {
        blocked: Arc<AtomicBool>,
        unavailable: bool,
        reads: Arc<AtomicUsize>,
    }
    impl Counters for Samples {
        fn sample(&mut self, _: Option<&crate::ai::vlm_worker::Adapter>) -> Sample {
            self.reads.fetch_add(1, Ordering::SeqCst);
            if self.blocked.load(Ordering::SeqCst) && self.unavailable {
                return Sample::Unavailable(CounterFailure {
                    site: FailureSite::Collect,
                    code: 1,
                });
            }
            Sample::Valid {
                utilization: if self.blocked.load(Ordering::SeqCst) {
                    99.0
                } else {
                    0.0
                },
                video_decode_busy: false,
                memory: MemoryByKind::auto_tag(u64::MAX).with_caption(u64::MAX),
            }
        }
    }
    for unavailable in [false, true] {
        let blocked = Arc::new(AtomicBool::new(true));
        let reads = Arc::new(AtomicUsize::new(0));
        let h = MultiHarness::with_options(
            policy(),
            &[Kind::AutoTag, Kind::Caption],
            false,
            None,
            Some(GpuGate::new(Box::new(Samples {
                blocked: blocked.clone(),
                unavailable,
                reads: reads.clone(),
            }))),
        );
        let reason = if unavailable {
            WaitReason::GpuUnavailable
        } else {
            WaitReason::GpuBusy
        };
        for notify in [false, true] {
            if notify {
                h.owner.inventory_waker()();
            }
            h.search(Kind::AutoTag).send(Ok(Search::Found(()))).unwrap();
            h.search(Kind::Caption).send(Ok(Search::More)).unwrap();
            h.search(Kind::Caption).send(Ok(Search::Found(()))).unwrap();
            if unavailable && !notify {
                h.wait(|r| *r == WaitReason::GpuMeasuring);
                let start = *h.clock.now.lock().unwrap();
                for i in 1..=2 {
                    let deadline = start + Duration::from_secs(5) * i;
                    while h.deadlines.recv_timeout(LIMIT).unwrap() != deadline {}
                    assert_eq!(reads.load(Ordering::SeqCst), i as usize);
                    *h.clock.now.lock().unwrap() = deadline;
                    h.owner.condition_waker()();
                }
            }
            h.wait(|r| *r == reason);
            assert_eq!(
                reads.load(Ordering::SeqCst),
                if unavailable { 3 } else { 1 }
            );
            assert!(h.events.try_recv().is_err());
            if unavailable {
                let deadline = *h.clock.now.lock().unwrap() + CONDITION_INTERVAL;
                while h.deadlines.recv_timeout(LIMIT).unwrap() != deadline {}
            } else {
                h.deadlines.recv_timeout(LIMIT).unwrap();
            }
        }
        blocked.store(false, Ordering::SeqCst);
        *h.clock.now.lock().unwrap() += CONDITION_INTERVAL;
        h.owner.condition_waker()();
        h.wait(|r| *r == WaitReason::GpuMeasuring);
        let deadline = if unavailable {
            let deadline = *h.clock.now.lock().unwrap() + Duration::from_secs(5);
            while h.deadlines.recv_timeout(LIMIT).unwrap() != deadline {}
            deadline
        } else {
            h.deadlines.recv_timeout(LIMIT).unwrap()
        };
        *h.clock.now.lock().unwrap() = deadline;
        h.owner.condition_waker()();
        let MultiEvent::Create(Kind::AutoTag, reply) = h.event() else {
            panic!("retained tag candidate")
        };
        reply.send(Ok(CreateOutcome::Created)).unwrap();
        h.search(Kind::AutoTag).send(Ok(Search::Exhausted)).unwrap();
        h.release().send(Ok(())).unwrap();
        let MultiEvent::Create(Kind::Caption, reply) = h.event() else {
            panic!("retained caption candidate")
        };
        reply.send(Ok(CreateOutcome::Created)).unwrap();
        h.search(Kind::Caption).send(Ok(Search::Exhausted)).unwrap();
        h.release().send(Ok(())).unwrap();
        h.wait(|r| *r == WaitReason::NoRemaining);
        h.finish();
    }
}

#[test]
fn input_during_disk_observation_interrupts_preparation_before_it_starts() {
    use crate::idle_prepare::observations::{Conditions, observe};
    use std::path::Path;
    struct InputConditions {
        clock: Arc<FakeClock>,
        last: Mutex<Option<Instant>>,
        armed: AtomicBool,
    }
    impl Conditions for InputConditions {
        fn last_input_elapsed(&self) -> Option<Duration> {
            self.last
                .lock()
                .unwrap()
                .map(|last| self.clock.now().duration_since(last))
        }
        fn power(&self) -> Power {
            Power::Ac
        }
        fn free_bytes(&self, _: &Path) -> std::io::Result<u64> {
            if self.armed.swap(false, Ordering::SeqCst) {
                let now = {
                    let mut now = self.clock.now.lock().unwrap();
                    *now += Duration::from_secs(1);
                    *now
                };
                *self.last.lock().unwrap() = Some(now);
            }
            Ok(u64::MAX)
        }
        fn wall_ms(&self) -> i64 {
            0
        }
    }
    struct Preparing {
        conditions: Arc<InputConditions>,
        reply: Sender<bool>,
        prepared: bool,
        created: bool,
    }
    impl Work for Preparing {
        type Candidate = ();
        fn observe(&mut self, _: &Policy, now: Instant) -> Observation {
            observe(
                self.conditions.as_ref(),
                now,
                Duration::from_secs(180),
                0,
                Path::new("Q:/fiction"),
                Path::new("Q:/fiction"),
            )
        }
        fn reset_plan(&mut self, _: KindSet, _: &mut IdlePrepareDb) -> Result<(), Failure> {
            Ok(())
        }
        fn discard_checks(&mut self) {}
        fn find_step(&mut self, _: Kind, _: &mut IdlePrepareDb) -> Result<Search<()>, Failure> {
            if self.created {
                return Ok(Search::Exhausted);
            }
            self.conditions.armed.store(true, Ordering::SeqCst);
            Ok(Search::Found(()))
        }
        fn preparation(&self, _: Kind) -> Option<Preparation> {
            self.prepared.then_some(Preparation::Ready)
        }
        fn prepare(&mut self, _: Kind, admission: &Admission) -> Result<Preparation, Failure> {
            let interrupted = admission.interrupted(self.conditions.as_ref());
            self.reply.send(interrupted).unwrap();
            self.prepared = !interrupted;
            Ok(if interrupted {
                Preparation::Interrupted
            } else {
                Preparation::Ready
            })
        }
        fn create(
            &mut self,
            _: Kind,
            _: (),
            _: &Admission,
            _: &mut IdlePrepareDb,
        ) -> Result<CreateOutcome, Failure> {
            self.created = true;
            Ok(CreateOutcome::Created)
        }
    }
    let (deadline, deadlines) = channel();
    let clock = Arc::new(FakeClock {
        now: Mutex::new(Instant::now()),
        automatic_deadlines: false,
        deadlines: deadline,
    });
    let conditions = Arc::new(InputConditions {
        clock: clock.clone(),
        last: Mutex::new(None),
        armed: AtomicBool::new(false),
    });
    let (reply, prepared) = channel();
    let dir = tempfile::tempdir().unwrap();
    let owner = IdlePrepareOwner::with_clock(policy(), &[Kind::Caption], clock.clone());
    owner
        .start(
            Preparing {
                conditions,
                reply,
                prepared: false,
                created: false,
            },
            dir.path().to_path_buf(),
        )
        .unwrap();
    assert!(prepared.recv_timeout(LIMIT).unwrap());
    owner.wait_for_status_for_test(|status| {
        matches!(
            status,
            Status::Waiting {
                reason: WaitReason::NotIdle,
                ..
            }
        )
    });
    let until = deadlines.recv_timeout(LIMIT).unwrap();
    *clock.now.lock().unwrap() = until;
    owner.condition_waker()();
    assert!(!prepared.recv_timeout(LIMIT).unwrap());
    owner.wait_for_status_for_test(|status| {
        matches!(
            status,
            Status::Waiting {
                reason: WaitReason::NoRemaining,
                ..
            }
        )
    });
    owner.stop();
    owner.wait_for_status_for_test(|status| *status == Status::Stopped);
}
