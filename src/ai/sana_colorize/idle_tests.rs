//! Real deadline waits with channel-gated inference; no sleeps or GPU access.
use super::*;

const IDLE: Duration = Duration::from_millis(100);
const GUARD: Duration = Duration::from_secs(10);

#[derive(Debug)]
enum IdleEvent {
    Loaded(PathBuf),
    Started(u8),
    Released(Instant),
}

enum Finish {
    Success,
    Failure,
}

struct IdleRunner {
    events: Sender<IdleEvent>,
    finish: Receiver<Finish>,
    releases: Arc<AtomicUsize>,
}

impl SanaRunner for IdleRunner {
    fn load_sessions(&mut self, root: &Path) -> Result<(), SessionLoadError> {
        self.events
            .send(IdleEvent::Loaded(root.to_owned()))
            .unwrap();
        Ok(())
    }

    fn release_sessions(&mut self) {
        self.releases.fetch_add(1, Ordering::SeqCst);
        let _ = self.events.send(IdleEvent::Released(Instant::now()));
    }

    fn infer(
        &mut self,
        input: &SanaInput,
        _: AiColorizeTags,
        cancelled: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AiColorizeResult>, String> {
        self.events.send(IdleEvent::Started(input.luma[0])).unwrap();
        match self.finish.recv_timeout(GUARD).unwrap() {
            Finish::Failure => Err("idle fixture inference failure".into()),
            Finish::Success => Ok((!cancelled()).then(|| AiColorizeResult {
                w: input.w,
                h: input.h,
                rgb: vec![input.luma[0]; input.w * input.h * 3],
            })),
        }
    }
}

struct IdleHarness {
    service: SanaColorizeService,
    events: Receiver<IdleEvent>,
    finish: Sender<Finish>,
    waits: Receiver<WorkerWaitObservation>,
    releases: Arc<AtomicUsize>,
    idle: Duration,
}

fn observe_waits(service: &SanaColorizeService) -> Receiver<WorkerWaitObservation> {
    let (tx, rx) = mpsc::channel();
    service.shared.state.lock().unwrap().wait_observer = Some(tx);
    service.shared.changed.notify_one();
    rx
}

impl IdleHarness {
    fn new(idle: Duration) -> Self {
        let (events_tx, events) = mpsc::channel();
        let (finish, finish_rx) = mpsc::channel();
        let releases = Arc::new(AtomicUsize::new(0));
        let service = SanaColorizeService::with_runner(
            Box::new(IdleRunner {
                events: events_tx,
                finish: finish_rx,
                releases: releases.clone(),
            }),
            None,
            Arc::new(AtomicUsize::new(0)),
            idle,
        )
        .unwrap();
        let waits = observe_waits(&service);
        service.set_admission(accepting());
        Self {
            service,
            events,
            finish,
            waits,
            releases,
            idle,
        }
    }

    fn submit(&self, value: u8, waker: Option<Waker>) -> AiColorizeTicket {
        let source = input(value);
        self.service.submit(
            key(&source),
            source,
            Default::default(),
            Priority::Background,
            waker,
        )
    }

    fn started(&self, value: u8) {
        assert!(
            matches!(self.events.recv_timeout(GUARD).unwrap(), IdleEvent::Started(v) if v == value)
        );
    }

    fn loaded(&self, root: &Path) {
        assert!(
            matches!(self.events.recv_timeout(GUARD).unwrap(), IdleEvent::Loaded(path) if path.as_path() == root)
        );
    }

    fn begin(&self, value: u8) -> AiColorizeTicket {
        let ticket = self.submit(value, None);
        self.loaded(Path::new(FIXTURE_MODEL_ROOT));
        self.started(value);
        ticket
    }

    fn complete(&self, ticket: &AiColorizeTicket, finish: Finish) -> TicketState {
        self.finish.send(finish).unwrap();
        ticket.wait_blocking(&AtomicBool::new(false)).unwrap()
    }

    fn waiting(&self, timed: bool, loaded: bool) -> WorkerWaitObservation {
        let deadline = Instant::now() + GUARD;
        loop {
            let wait = self
                .waits
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap();
            if wait.revision == self.service.revision()
                && wait.timeout.is_some() == timed
                && wait.idle_since.is_some() == loaded
            {
                return wait;
            }
        }
    }

    fn released(&self) -> Instant {
        match self.events.recv_timeout(GUARD).unwrap() {
            IdleEvent::Released(at) => at,
            event => panic!("expected release, got {event:?}"),
        }
    }

    fn idle_release(&self, since: Instant) {
        let released = self.released();
        assert!(
            released.duration_since(since) >= self.idle,
            "released before inference's idle deadline"
        );
    }

    fn quiet_for(&self, duration: Duration) {
        assert!(matches!(
            self.events.recv_timeout(duration),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
    }

    fn returned_expired_lease(&self, lease: ExportLease) {
        drop(lease);
        let deadline = Instant::now() + GUARD;
        loop {
            let wait = self
                .waits
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap();
            assert!(
                wait.timeout.is_none(),
                "returning an expired lease must not start another idle period"
            );
            if wait.idle_since.is_none() {
                break;
            }
        }
    }
}

#[test]
fn ai_colorize_idle_deadline_releases_once_and_reload_reports_loading() {
    let h = IdleHarness::new(IDLE);
    for value in [1, 2] {
        let (waker, wakes) = loading_observer(&h.service);
        let ticket = h.submit(value, Some(waker));
        assert!(wakes.recv_timeout(GUARD).unwrap());
        assert!(!wakes.recv_timeout(GUARD).unwrap());
        h.loaded(Path::new(FIXTURE_MODEL_ROOT));
        h.started(value);
        assert_eq!(h.releases.load(Ordering::SeqCst), usize::from(value - 1));
        assert!(matches!(
            h.complete(&ticket, Finish::Success),
            TicketState::Ready(_)
        ));
        let wait = h.waiting(true, true);
        h.idle_release(wait.idle_since.unwrap());
        h.waiting(false, false);
        h.quiet_for(IDLE * 2);
        assert_eq!(h.releases.load(Ordering::SeqCst), usize::from(value));
    }
}

#[test]
fn ai_colorize_idle_new_request_keeps_sessions_and_restarts_completion_clock() {
    let h = IdleHarness::new(IDLE);
    let first = h.begin(3);
    // Queue before the first completion; this request cannot arrive after its deadline.
    let second = h.submit(4, None);
    assert!(matches!(
        h.complete(&first, Finish::Success),
        TicketState::Ready(_)
    ));
    h.started(4); // No intervening release/load, even if the worker was delayed.
    h.quiet_for(IDLE * 2); // The previous inference's deadline passes while active.
    assert_eq!(h.releases.load(Ordering::SeqCst), 0);
    assert!(matches!(
        h.complete(&second, Finish::Success),
        TicketState::Ready(_)
    ));
    let wait = h.waiting(true, true);
    h.idle_release(wait.idle_since.unwrap());
    assert_eq!(h.releases.load(Ordering::SeqCst), 1);
}

#[test]
fn ai_colorize_idle_multiple_export_leases_hold_past_deadline_without_resetting_clock() {
    let h = IdleHarness::new(IDLE);
    let first_lease = h.service.export_lease();
    let last_lease = h.service.export_lease();
    let ticket = h.begin(5);
    assert!(matches!(
        h.complete(&ticket, Finish::Success),
        TicketState::Ready(_)
    ));
    let wait = h.waiting(false, true);
    h.quiet_for(IDLE * 2);
    assert_eq!(h.releases.load(Ordering::SeqCst), 0);
    drop(first_lease);
    assert_eq!(h.service.shared.state.lock().unwrap().export_leases, 1);
    assert_eq!(h.releases.load(Ordering::SeqCst), 0);
    h.returned_expired_lease(last_lease);
    h.idle_release(wait.idle_since.unwrap());
    assert_eq!(h.releases.load(Ordering::SeqCst), 1);
}

#[test]
fn ai_colorize_priority_changes_wake_idle_worker_without_resetting_session_clock() {
    let h = IdleHarness::new(IDLE);
    let lease = h.service.export_lease();
    let ticket = h.begin(11);
    h.complete(&ticket, Finish::Success);
    let since = h.waiting(false, true).idle_since.unwrap();
    let owner = ticket.priority().clone();
    for priority in [Priority::Display, Priority::Background] {
        // set itself takes the queue lock after the wait observation, placing
        // the worker in Condvar::wait before notifying, without sleeps.
        assert!(owner.set(priority));
        assert!(!owner.set(priority));
        let wait = h.waiting(false, true);
        assert_eq!(wait.idle_since, Some(since));
        assert_eq!(h.releases.load(Ordering::SeqCst), 0);
    }
    drop(lease);
    h.idle_release(since);
    assert_eq!(h.releases.load(Ordering::SeqCst), 1);
}

#[test]
fn ai_colorize_idle_early_lease_return_waits_only_for_remaining_deadline() {
    // Leave scheduler headroom for observing and returning the lease before expiry.
    let h = IdleHarness::new(Duration::from_secs(1));
    let lease = h.service.export_lease();
    let ticket = h.begin(6);
    assert!(matches!(
        h.complete(&ticket, Finish::Success),
        TicketState::Ready(_)
    ));
    let since = h.waiting(false, true).idle_since.unwrap();
    assert!(since.elapsed() < h.idle);
    assert_eq!(h.releases.load(Ordering::SeqCst), 0);
    drop(lease);
    let wait = h.waiting(true, true);
    assert_eq!(
        wait.idle_since,
        Some(since),
        "lease return must not change the inference clock"
    );
    assert!(wait.timeout.unwrap() < h.idle);
    h.idle_release(since);
}

#[test]
fn ai_colorize_idle_closed_and_pack_change_release_immediately_despite_lease() {
    let h = IdleHarness::new(SANA_SESSION_IDLE_RELEASE);
    let _lease = h.service.export_lease();
    let first = h.begin(7);
    h.complete(&first, Finish::Success);
    let since = h.waiting(false, true).idle_since.unwrap();
    h.service
        .set_admission(Admission::Closed(ClosedReason::ModeRestricted));
    assert!(h.released().duration_since(since) < h.idle);
    let next_root = PathBuf::from("ai-colorize-idle-second-pack");
    h.service
        .set_admission(Admission::Accepting(next_root.clone()));
    let second = h.submit(8, None);
    h.loaded(&next_root);
    h.started(8);
    h.complete(&second, Finish::Success);
    let since = h.waiting(false, true).idle_since.unwrap();
    h.service
        .set_admission(Admission::Accepting("ai-colorize-idle-third-pack".into()));
    assert!(h.released().duration_since(since) < h.idle);
    assert_eq!(h.releases.load(Ordering::SeqCst), 2);
}

#[test]
fn ai_colorize_idle_failed_and_suspended_cancelled_inference_refresh_completion_clock() {
    for cancelled in [false, true] {
        let h = IdleHarness::new(IDLE);
        let lease = h.service.export_lease();
        let first = h.begin(9);
        h.complete(&first, Finish::Success);
        let previous = h.waiting(false, true).idle_since.unwrap();
        let second = h.submit(10, None);
        h.started(10);
        h.quiet_for(IDLE * 2);
        if cancelled {
            h.service
                .set_admission(Admission::Suspended(SuspensionReason::Remote));
        }
        let state = h.complete(
            &second,
            if cancelled {
                Finish::Success
            } else {
                Finish::Failure
            },
        );
        if cancelled {
            assert!(matches!(state, TicketState::Cancelled(_)));
        } else {
            assert!(matches!(state, TicketState::Failed(_)));
        }
        let since = h.waiting(false, true).idle_since.unwrap();
        assert!(since.duration_since(previous) >= IDLE * 2);
        h.quiet_for(IDLE * 2);
        assert_eq!(h.releases.load(Ordering::SeqCst), 0);
        h.returned_expired_lease(lease);
        h.idle_release(since);
    }
}

#[test]
fn ai_colorize_idle_unloaded_worker_never_enters_timed_wait() {
    let h = IdleHarness::new(IDLE);
    h.waiting(false, false);
    let deadline = Instant::now() + IDLE * 2;
    loop {
        match h
            .waits
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(wait) => assert!(wait.timeout.is_none() && wait.idle_since.is_none()),
            Err(mpsc::RecvTimeoutError::Timeout) => break,
            Err(error) => panic!("idle worker stopped: {error}"),
        }
    }
    assert_eq!(h.releases.load(Ordering::SeqCst), 0);
    assert!(h.events.try_recv().is_err());
}

#[test]
fn ai_colorize_idle_cancelled_session_load_expires_without_first_inference() {
    struct LoadingRunner {
        entered: Sender<()>,
        resume: Receiver<()>,
        releases: Sender<Instant>,
    }
    impl SanaRunner for LoadingRunner {
        fn load_sessions(&mut self, _: &Path) -> Result<(), SessionLoadError> {
            self.entered.send(()).unwrap();
            self.resume.recv_timeout(GUARD).unwrap();
            Ok(())
        }
        fn release_sessions(&mut self) {
            let _ = self.releases.send(Instant::now());
        }
        fn infer(
            &mut self,
            _: &SanaInput,
            _: AiColorizeTags,
            _: &mut dyn FnMut() -> bool,
        ) -> Result<Option<AiColorizeResult>, String> {
            panic!("abandoned session load must not infer");
        }
    }
    let (entered_tx, entered) = mpsc::channel();
    let (resume, resume_rx) = mpsc::channel();
    let (released_tx, released) = mpsc::channel();
    let service = SanaColorizeService::with_runner(
        Box::new(LoadingRunner {
            entered: entered_tx,
            resume: resume_rx,
            releases: released_tx,
        }),
        None,
        Arc::new(AtomicUsize::new(0)),
        IDLE,
    )
    .unwrap();
    let waits = observe_waits(&service);
    service.set_admission(accepting());
    let source = input(11);
    let ticket = service.submit(
        key(&source),
        source,
        Default::default(),
        Priority::Display,
        None,
    );
    entered.recv_timeout(GUARD).unwrap();
    drop(ticket);
    resume.send(()).unwrap();
    assert!(service.wait_idle_blocking(&AtomicBool::new(false)));
    let since = loop {
        let wait = waits.recv_timeout(GUARD).unwrap();
        if wait.timeout.is_some() {
            break wait.idle_since.unwrap();
        }
    };
    assert!(released.recv_timeout(GUARD).unwrap().duration_since(since) >= IDLE);
}
