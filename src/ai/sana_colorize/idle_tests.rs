//! Real deadline waits with channel-gated inference; no sleeps or GPU access.
use super::*;

const IDLE: Duration = Duration::from_millis(100);
const GUARD: Duration = Duration::from_secs(10);

#[derive(Clone, Copy)]
enum EmptyTrayTarget {
    ActiveFinished,
    AdmissionCancelled,
    QueueAbandoned,
}

#[test]
fn ai_colorize_disk_hit_clears_tray_before_immediate_next_request() {
    empty_tray_target_does_not_affect_next_request(EmptyTrayTarget::ActiveFinished);
}

#[test]
fn ai_colorize_admission_cancel_clears_tray_before_immediate_next_request() {
    empty_tray_target_does_not_affect_next_request(EmptyTrayTarget::AdmissionCancelled);
}

#[test]
fn ai_colorize_abandoned_queue_clears_tray_before_immediate_next_request() {
    empty_tray_target_does_not_affect_next_request(EmptyTrayTarget::QueueAbandoned);
}

fn empty_tray_target_does_not_affect_next_request(boundary: EmptyTrayTarget) {
    for kind in [AiColorizeInputKind::Sana, AiColorizeInputKind::LightV6] {
        let directory = tempfile::tempdir().unwrap();
        let h = IdleHarness::with_kind(
            SANA_SESSION_IDLE_RELEASE,
            Some(AiColorizeDiskCache::new(directory.path())),
            kind,
        );
        let mut cached_source = (*input(41)).clone();
        cached_source.kind = kind;
        let cached_key = if kind == AiColorizeInputKind::Sana {
            key(&cached_source)
        } else {
            h.service.key_for(&cached_source, Default::default())
        };
        h.service.shared.disk.as_ref().unwrap().store(
            cached_key,
            &AiColorizeResult {
                w: 32,
                h: 32,
                rgb: vec![41; 32 * 32 * 3],
            },
        );
        let (published_tx, published) = mpsc::channel();
        let (continue_publication, continue_rx) = mpsc::channel();
        let continue_rx = Mutex::new(Some(continue_rx));
        let shared = Arc::downgrade(&h.service.shared);
        let context = egui::Context::default();
        context.set_repaint_observer(move |_| {
            let Some(shared) = shared.upgrade() else {
                return;
            };
            let ready = {
                let state = shared.state.lock().unwrap();
                state.active.as_ref().is_some_and(|active| {
                    active.key == cached_key
                        && active
                            .subscribers
                            .iter()
                            .filter_map(|slot| slot.upgrade())
                            .any(|slot| {
                                slot.terminal.get().is_some_and(|terminal| {
                                    matches!(&terminal.state, TicketState::Ready(_))
                                })
                            })
                })
            };
            // Loading-edge repaints are not terminal publication. Claim the
            // gate once by state, never by the number of repaint callbacks.
            if ready && let Some(resume) = continue_rx.lock().unwrap().take() {
                published_tx.send(()).unwrap();
                resume.recv_timeout(GUARD).unwrap();
            }
        });
        let (cleared_tx, cleared) = mpsc::channel();
        let (resume_worker, resume_rx) = mpsc::channel();
        h.service.shared.state.lock().unwrap().active_cleared_gate = Some((cleared_tx, resume_rx));
        let cached = h.submit(
            41,
            Some(Waker {
                context,
                viewport: egui::ViewportId::ROOT,
            }),
        );
        published.recv_timeout(GUARD).unwrap();
        assert!(matches!(cached.state(), TicketState::Ready(_)));
        // Disk reuse has produced a result without creating any sessions. The
        // terminal waker holds the worker just before its active=None boundary.
        h.service.request_early_release();
        {
            let state = h.service.shared.state.lock().unwrap();
            assert!(state.active.is_some() && state.loaded_sessions.is_none());
            assert!(state.early_release);
        }
        continue_publication.send(()).unwrap();
        cleared.recv_timeout(GUARD).unwrap();
        assert!(matches!(cached.state(), TicketState::Ready(_)));
        assert!(!h.service.shared.state.lock().unwrap().early_release);

        if !matches!(boundary, EmptyTrayTarget::ActiveFinished) {
            let queued = h.submit(42, None);
            h.service.request_early_release();
            assert!(h.service.shared.state.lock().unwrap().early_release);
            match boundary {
                EmptyTrayTarget::AdmissionCancelled => {
                    h.service
                        .set_admission(Admission::Suspended(SuspensionReason::Remote));
                    assert!(matches!(queued.state(), TicketState::Cancelled(_)));
                }
                EmptyTrayTarget::QueueAbandoned => {
                    drop(queued);
                    let mut state = h.service.shared.state.lock().unwrap();
                    // Invoke the worker's actual prune transition under its
                    // lock while the worker is parked outside that lock.
                    assert!(pop_next(&mut state, false).is_none());
                }
                EmptyTrayTarget::ActiveFinished => unreachable!(),
            }
            assert!(!h.service.shared.state.lock().unwrap().early_release);
            h.service.set_admission(accepting());
        }

        // Submit before the worker can re-enter its idle/wait loop. The old
        // implementation carried the empty target's tray flag into this load.
        let next = h.submit(43, None);
        resume_worker.send(()).unwrap();
        h.loaded(Path::new(FIXTURE_MODEL_ROOT));
        h.started(43);
        assert!(matches!(
            h.complete(&next, Finish::Success),
            TicketState::Ready(_)
        ));
        h.waiting(true, true);
        let state = h.service.shared.state.lock().unwrap();
        assert!(!state.early_release);
        assert_eq!(h.releases.load(Ordering::SeqCst), 0);
        let since = state.loaded_sessions.as_ref().unwrap().idle_since;
        assert_eq!(session_idle_timeout(&state, since, h.idle), Some(h.idle));
    }
}

#[test]
fn ai_colorize_tray_releases_once_and_next_use_keeps_normal_deadline() {
    for kind in [AiColorizeInputKind::Sana, AiColorizeInputKind::LightV6] {
        let h = IdleHarness::with_kind(SANA_SESSION_IDLE_RELEASE, None, kind);
        h.waiting(false, false);
        h.service.request_early_release(); // Unused requests cannot leak to a later load.
        assert!(!h.service.shared.state.lock().unwrap().early_release);
        let first = h.begin(31);
        h.complete(&first, Finish::Success);
        h.waiting(true, true);
        h.service.request_early_release();
        h.released();
        h.waiting(false, false);
        assert_eq!(h.releases.load(Ordering::SeqCst), 1);
        h.service.request_early_release();
        assert!(!h.service.shared.state.lock().unwrap().early_release);
        let second = h.begin(32);
        h.complete(&second, Finish::Success);
        h.waiting(true, true);
        let state = h.service.shared.state.lock().unwrap();
        let since = state.loaded_sessions.as_ref().unwrap().idle_since;
        assert!(!state.early_release);
        assert_eq!(session_idle_timeout(&state, since, h.idle), Some(h.idle));
        assert_eq!(
            session_idle_timeout(&state, since + h.idle - Duration::from_nanos(1), h.idle),
            Some(Duration::from_nanos(1))
        );
        assert_eq!(
            session_idle_timeout(&state, since + h.idle, h.idle),
            Some(Duration::ZERO)
        );
        assert_eq!(h.releases.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn ai_colorize_tray_waits_for_queued_requests_and_last_export_lease() {
    for kind in [AiColorizeInputKind::Sana, AiColorizeInputKind::LightV6] {
        let h = IdleHarness::with_kind(SANA_SESSION_IDLE_RELEASE, None, kind);
        let first = h.begin(33);
        let second = h.submit(34, None);
        h.service.request_early_release();
        {
            let state = h.service.shared.state.lock().unwrap();
            assert!(state.early_release);
            assert_eq!(
                session_idle_timeout(&state, Instant::now() + h.idle, h.idle),
                None
            );
        }
        h.complete(&first, Finish::Success);
        h.started(34); // A release/reload here would be the next event instead.
        assert_eq!(h.releases.load(Ordering::SeqCst), 0);
        let first_lease = h.service.export_lease();
        let last_lease = h.service.export_lease();
        h.complete(&second, Finish::Success);
        h.waiting(false, true);
        drop(first_lease);
        {
            let state = h.service.shared.state.lock().unwrap();
            assert_eq!(state.export_leases, 1);
            assert!(state.early_release);
            assert_eq!(
                session_idle_timeout(&state, Instant::now() + h.idle, h.idle),
                None
            );
            assert_eq!(h.releases.load(Ordering::SeqCst), 0);
        }
        drop(last_lease);
        h.released();
        h.waiting(false, false);
        assert!(!h.service.shared.state.lock().unwrap().early_release);
    }
}

#[test]
fn ai_colorize_tray_request_during_initial_loading_survives_success_or_cancellation() {
    for kind in [AiColorizeInputKind::Sana, AiColorizeInputKind::LightV6] {
        for cancel in [false, true] {
            let (entered_tx, entered) = mpsc::channel();
            let (resume, resume_rx) = mpsc::channel();
            let service = SanaColorizeService::with_runner_for_kind(
                Box::new(LoadBoundaryRunner {
                    entered: entered_tx,
                    resume: resume_rx,
                    outcome: LoadBoundaryOutcome::Success,
                }),
                None,
                Arc::new(AtomicUsize::new(0)),
                SANA_SESSION_IDLE_RELEASE,
                kind,
            )
            .unwrap();
            let waits = observe_waits(&service);
            service.set_admission(accepting());
            let mut source = (*input(35)).clone();
            source.kind = kind;
            let source = Arc::new(source);
            let ticket = service.submit(
                service.key_for(&source, Default::default()),
                source,
                Default::default(),
                Priority::Display,
                None,
            );
            entered.recv_timeout(GUARD).unwrap();
            while waits.try_recv().is_ok() {} // Discard waits before the gated load.
            service.request_early_release();
            {
                let state = service.shared.state.lock().unwrap();
                assert!(state.loaded_sessions.is_none());
                assert!(state.active.is_some());
                assert!(state.early_release);
            }
            if cancel {
                drop(ticket);
            }
            resume.send(()).unwrap();
            if !cancel {
                entered.recv_timeout(GUARD).unwrap(); // First inference still runs.
                assert!(service.shared.state.lock().unwrap().early_release);
                resume.send(()).unwrap();
            }
            let wait = waits.recv_timeout(GUARD).unwrap();
            assert!(wait.timeout.is_none() && wait.idle_since.is_none());
            assert!(!service.shared.state.lock().unwrap().early_release);
        }
    }
}

#[test]
fn ai_colorize_pack_change_clears_tray_request_before_next_model() {
    for kind in [AiColorizeInputKind::Sana, AiColorizeInputKind::LightV6] {
        let h = IdleHarness::with_kind(SANA_SESSION_IDLE_RELEASE, None, kind);
        let lease = h.service.export_lease();
        let first = h.begin(36);
        h.service.request_early_release();
        h.complete(&first, Finish::Success);
        h.waiting(false, true);
        let root = PathBuf::from("ai-idle-tray-replacement");
        h.service.set_admission(Admission::Accepting(root.clone()));
        h.released();
        let second = h.submit(37, None);
        h.loaded(&root);
        h.started(37);
        h.complete(&second, Finish::Success);
        h.waiting(false, true);
        {
            let state = h.service.shared.state.lock().unwrap();
            assert!(!state.early_release);
            assert_eq!(h.releases.load(Ordering::SeqCst), 1);
        }
        drop(lease);
        h.waiting(true, true);
        let state = h.service.shared.state.lock().unwrap();
        let since = state.loaded_sessions.as_ref().unwrap().idle_since;
        assert_eq!(session_idle_timeout(&state, since, h.idle), Some(h.idle));
    }
}

#[test]
fn ai_colorize_failed_load_clears_tray_request_at_empty_worker_boundary() {
    for outcome in [
        LoadBoundaryOutcome::ProviderFailure,
        LoadBoundaryOutcome::ModelFailure,
    ] {
        let (entered_tx, entered) = mpsc::channel();
        let (resume, resume_rx) = mpsc::channel();
        let service = SanaColorizeService::with_runner(
            Box::new(LoadBoundaryRunner {
                entered: entered_tx,
                resume: resume_rx,
                outcome,
            }),
            None,
            Arc::new(AtomicUsize::new(0)),
            SANA_SESSION_IDLE_RELEASE,
        )
        .unwrap();
        let waits = observe_waits(&service);
        service.set_admission(accepting());
        let source = input(38);
        let _ticket = service.submit(
            key(&source),
            source,
            Default::default(),
            Priority::Display,
            None,
        );
        entered.recv_timeout(GUARD).unwrap();
        while waits.try_recv().is_ok() {}
        service.request_early_release();
        resume.send(()).unwrap();
        let wait = waits.recv_timeout(GUARD).unwrap();
        assert!(wait.timeout.is_none() && wait.idle_since.is_none());
        assert!(!service.shared.state.lock().unwrap().early_release);
    }
}

#[test]
fn ai_colorize_device_loss_clears_tray_request_before_reload() {
    for kind in [AiColorizeInputKind::Sana, AiColorizeInputKind::LightV6] {
        let h = Harness::with_kind(false, accepting(), SANA_SESSION_IDLE_RELEASE, kind);
        let waits = observe_waits(&h.service);
        let ticket = h.begin(39);
        while waits.try_recv().is_ok() {}
        h.service.request_early_release();
        h.commands.send(Command::LoseDevice).unwrap();
        h.expect(Event::Released);
        assert!(matches!(
            ticket.wait_blocking(&AtomicBool::new(false)).unwrap(),
            TicketState::Failed(_)
        ));
        let wait = waits.recv_timeout(GUARD).unwrap();
        assert!(wait.timeout.is_none() && wait.idle_since.is_none());
        assert!(!h.service.shared.state.lock().unwrap().early_release);
        let next = h.begin(40);
        h.finish(&next);
        let wait = waits.recv_timeout(GUARD).unwrap();
        assert!(wait.timeout.is_some() && wait.idle_since.is_some());
        let state = h.service.shared.state.lock().unwrap();
        let since = state.loaded_sessions.as_ref().unwrap().idle_since;
        assert_eq!(
            session_idle_timeout(&state, since, SANA_SESSION_IDLE_RELEASE),
            Some(SANA_SESSION_IDLE_RELEASE)
        );
    }
}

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
    ) -> Result<Option<AiColorizeResult>, SanaInferError> {
        self.events.send(IdleEvent::Started(input.luma[0])).unwrap();
        match self.finish.recv_timeout(GUARD).unwrap() {
            Finish::Failure => Err(SanaInferError {
                reason: "idle fixture inference failure".into(),
                device_lost: false,
            }),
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
        Self::with_disk(idle, None)
    }

    fn with_disk(idle: Duration, disk: Option<AiColorizeDiskCache>) -> Self {
        Self::with_kind(idle, disk, AiColorizeInputKind::Sana)
    }

    fn with_kind(
        idle: Duration,
        disk: Option<AiColorizeDiskCache>,
        kind: AiColorizeInputKind,
    ) -> Self {
        let (events_tx, events) = mpsc::channel();
        let (finish, finish_rx) = mpsc::channel();
        let releases = Arc::new(AtomicUsize::new(0));
        let service = SanaColorizeService::with_runner_for_kind(
            Box::new(IdleRunner {
                events: events_tx,
                finish: finish_rx,
                releases: releases.clone(),
            }),
            disk,
            Arc::new(AtomicUsize::new(0)),
            idle,
            kind,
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
        let mut source = (*input(value)).clone();
        source.kind = self.service.shared.kind;
        let source = Arc::new(source);
        let key = if source.kind == AiColorizeInputKind::Sana {
            key(&source)
        } else {
            self.service.key_for(&source, AiColorizeTags::default())
        };
        self.service
            .submit(key, source, Default::default(), Priority::Background, waker)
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
    ai_colorize_idle_deadline_releases_once_and_reload_reports_loading_for_kind(
        AiColorizeInputKind::Sana,
    );
}

#[test]
fn light_v6_idle_deadline_releases_once_and_reload_reports_loading() {
    ai_colorize_idle_deadline_releases_once_and_reload_reports_loading_for_kind(
        AiColorizeInputKind::LightV6,
    );
}

fn ai_colorize_idle_deadline_releases_once_and_reload_reports_loading_for_kind(
    kind: AiColorizeInputKind,
) {
    let h = IdleHarness::with_kind(IDLE, None, kind);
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
    ai_colorize_idle_new_request_keeps_sessions_and_restarts_completion_clock_for_kind(
        AiColorizeInputKind::Sana,
    );
}

#[test]
fn light_v6_idle_new_request_keeps_sessions_and_restarts_completion_clock() {
    ai_colorize_idle_new_request_keeps_sessions_and_restarts_completion_clock_for_kind(
        AiColorizeInputKind::LightV6,
    );
}

fn ai_colorize_idle_new_request_keeps_sessions_and_restarts_completion_clock_for_kind(
    kind: AiColorizeInputKind,
) {
    let h = IdleHarness::with_kind(IDLE, None, kind);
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
    ai_colorize_idle_multiple_export_leases_hold_past_deadline_without_resetting_clock_for_kind(
        AiColorizeInputKind::Sana,
    );
}

#[test]
fn light_v6_idle_multiple_export_leases_hold_past_deadline_without_resetting_clock() {
    ai_colorize_idle_multiple_export_leases_hold_past_deadline_without_resetting_clock_for_kind(
        AiColorizeInputKind::LightV6,
    );
}

fn ai_colorize_idle_multiple_export_leases_hold_past_deadline_without_resetting_clock_for_kind(
    kind: AiColorizeInputKind,
) {
    let h = IdleHarness::with_kind(IDLE, None, kind);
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
    ai_colorize_idle_closed_and_pack_change_release_immediately_despite_lease_for_kind(
        AiColorizeInputKind::Sana,
    );
}

#[test]
fn light_v6_idle_closed_and_pack_change_release_immediately_despite_lease() {
    ai_colorize_idle_closed_and_pack_change_release_immediately_despite_lease_for_kind(
        AiColorizeInputKind::LightV6,
    );
}

fn ai_colorize_idle_closed_and_pack_change_release_immediately_despite_lease_for_kind(
    kind: AiColorizeInputKind,
) {
    let h = IdleHarness::with_kind(SANA_SESSION_IDLE_RELEASE, None, kind);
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
        ) -> Result<Option<AiColorizeResult>, SanaInferError> {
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

#[test]
fn ai_colorize_idle_cached_display_changes_extend_deadline_until_reading_stops() {
    // Use the existing injectable deadline, not a production 60-second wait.
    let temp = tempfile::tempdir().unwrap();
    let disk = AiColorizeDiskCache::new(temp.path());
    let disk_key = key(&input(25));
    disk.store(
        disk_key,
        &AiColorizeResult {
            w: 32,
            h: 32,
            rgb: vec![125; 32 * 32 * 3],
        },
    );
    let h = IdleHarness::with_disk(Duration::from_secs(1), Some(disk));
    let first = h.begin(21);
    h.complete(&first, Finish::Success);
    let initial = h.waiting(true, true).idle_since.unwrap();
    let mut previous = initial;
    for value in [21, 25, 21, 25, 21, 25] {
        h.quiet_for(IDLE * 2);
        if value == 25 {
            // Force the real worker disk-hit path, rather than its memory LRU.
            h.service
                .shared
                .state
                .lock()
                .unwrap()
                .memory
                .retain(|(key, _)| *key != disk_key);
        }
        let cached = h.submit(value, None);
        assert!(matches!(
            cached.wait_blocking(&AtomicBool::new(false)).unwrap(),
            TicketState::Ready(_)
        ));
        // A display-unit commit, rather than the cache lookup, is the activity.
        h.service.note_display_activity();
        let since = loop {
            let wait = h.waiting(true, true);
            if wait.idle_since.unwrap() > previous {
                break wait.idle_since.unwrap();
            }
        };
        assert!(since > previous);
        previous = since;
        assert_eq!(h.releases.load(Ordering::SeqCst), 0);
    }
    assert!(previous.duration_since(initial) >= h.idle);
    // No more page operations: the deadline is not refreshed by repaints.
    h.idle_release(previous);
    h.waiting(false, false);
    assert_eq!(h.releases.load(Ordering::SeqCst), 1);
}

#[test]
fn ai_colorize_idle_display_activity_ignores_unloaded_and_stopped_admission() {
    for admission in [
        Admission::Suspended(SuspensionReason::Remote),
        Admission::Closed(ClosedReason::ModeRestricted),
    ] {
        let h = IdleHarness::new(SANA_SESSION_IDLE_RELEASE);
        h.waiting(false, false);
        h.service.note_display_activity();
        assert!(
            h.service
                .shared
                .state
                .lock()
                .unwrap()
                .display_activity_at
                .is_none()
        );
        assert!(
            h.events.try_recv().is_err(),
            "activity must never load sessions"
        );
        let _lease = h.service.export_lease();
        let first = h.begin(22);
        h.complete(&first, Finish::Success);
        let since = h.waiting(false, true).idle_since.unwrap();
        let closed = matches!(admission, Admission::Closed(_));
        h.service.set_admission(admission);
        h.waiting(false, !closed);
        h.service.note_display_activity();
        let state = h.service.shared.state.lock().unwrap();
        assert!(state.display_activity_at.is_none());
        if let Some(loaded) = &state.loaded_sessions {
            assert_eq!(loaded.idle_since, since);
        }
    }
}

#[test]
fn ai_colorize_idle_export_cache_reuse_does_not_refresh_clock() {
    let h = IdleHarness::new(IDLE);
    let lease = h.service.export_lease();
    let first = h.begin(23);
    h.complete(&first, Finish::Success);
    let since = h.waiting(false, true).idle_since.unwrap();
    h.quiet_for(IDLE * 2);
    // An export may acquire another operation lease and reuse cached output.
    // Neither action is a display-unit activity message.
    let other_lease = h.service.export_lease();
    let cached = h.submit(23, None);
    assert!(matches!(cached.state(), TicketState::Ready(_)));
    assert_eq!(h.service.display_activity_calls_for_test(), 0);
    assert_eq!(
        h.service
            .shared
            .state
            .lock()
            .unwrap()
            .loaded_sessions
            .as_ref()
            .unwrap()
            .idle_since,
        since
    );
    drop(other_lease);
    h.returned_expired_lease(lease);
    h.idle_release(since);
}

#[test]
fn ai_colorize_idle_activity_during_lease_keeps_event_time_until_return() {
    let h = IdleHarness::new(IDLE);
    let lease = h.service.export_lease();
    let first = h.begin(24);
    h.complete(&first, Finish::Success);
    let since = h.waiting(false, true).idle_since.unwrap();
    h.service.note_display_activity();
    let at = {
        let state = h.service.shared.state.lock().unwrap();
        // A Condvar may wake spuriously; consumption still uses the event time.
        state
            .display_activity_at
            .unwrap_or_else(|| state.loaded_sessions.as_ref().unwrap().idle_since)
    };
    assert!(at >= since);
    h.quiet_for(IDLE * 2);
    assert_eq!(h.releases.load(Ordering::SeqCst), 0);
    h.returned_expired_lease(lease);
    // Processing the queued message must not start a fresh minute now.
    h.idle_release(at);
    assert_eq!(h.releases.load(Ordering::SeqCst), 1);
}

#[test]
fn ai_colorize_idle_display_message_during_inference_does_not_rewind_completion_clock() {
    let h = IdleHarness::new(IDLE);
    let _lease = h.service.export_lease();
    let ticket = h.begin(26);
    h.service.note_display_activity();
    let at = h
        .service
        .shared
        .state
        .lock()
        .unwrap()
        .display_activity_at
        .unwrap();
    h.quiet_for(IDLE * 2); // The gated inference is still running, without sleeps.
    h.complete(&ticket, Finish::Success);
    let since = h.waiting(false, true).idle_since.unwrap();
    assert!(
        since > at,
        "the later inference completion owns the deadline"
    );
    assert!(
        h.service
            .shared
            .state
            .lock()
            .unwrap()
            .display_activity_at
            .is_none()
    );
}
