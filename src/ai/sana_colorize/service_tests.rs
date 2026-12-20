use super::*;
use std::sync::mpsc::{self, Receiver, Sender};

#[path = "idle_tests.rs"]
mod ai_colorize_idle_tests;

#[path = "priority_tests.rs"]
mod ai_colorize_priority_tests;

#[path = "ai_1126_tests.rs"]
mod ai_1126_tests;

const FIXTURE_MODEL_ROOT: &str = "ai-colorize-test-models";

#[derive(Clone, Copy)]
enum LoadBoundaryOutcome {
    Success,
    ProviderFailure,
    ModelFailure,
    Panic,
    Shutdown,
}

struct LoadBoundaryRunner {
    entered: Sender<()>,
    resume: Receiver<()>,
    outcome: LoadBoundaryOutcome,
}

impl SanaRunner for LoadBoundaryRunner {
    fn load_sessions(&mut self, _: &Path) -> Result<(), SessionLoadError> {
        self.entered.send(()).unwrap();
        self.resume.recv_timeout(Duration::from_secs(10)).unwrap();
        match self.outcome {
            LoadBoundaryOutcome::Success | LoadBoundaryOutcome::Shutdown => Ok(()),
            LoadBoundaryOutcome::ProviderFailure => Err(SessionLoadError::DirectMlUnavailable(
                "fake unavailable".into(),
            )),
            LoadBoundaryOutcome::ModelFailure => {
                Err(SessionLoadError::Failed("fake model failure".into()))
            }
            LoadBoundaryOutcome::Panic => panic!("injected session loading panic"),
        }
    }

    fn release_sessions(&mut self) {}

    fn infer(
        &mut self,
        input: &SanaInput,
        _: AiColorizeTags,
        _: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AiColorizeResult>, SanaInferError> {
        self.entered.send(()).unwrap();
        self.resume.recv_timeout(Duration::from_secs(10)).unwrap();
        Ok(Some(AiColorizeResult {
            w: input.w,
            h: input.h,
            rgb: vec![100; input.w * input.h * 3],
        }))
    }
}

fn loading_observer(service: &SanaColorizeService) -> (Waker, Receiver<bool>) {
    let context = egui::Context::default();
    let shared = Arc::downgrade(&service.shared);
    let (tx, rx) = mpsc::channel();
    context.set_repaint_observer(move |_| {
        if let Some(shared) = shared.upgrade() {
            // The callback can observe the new value: neither load-edge nor
            // terminal callbacks hold the service's queue mutex.
            let loading = shared
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .loading_sessions;
            let _ = tx.send(loading);
        }
    });
    (
        Waker {
            context,
            viewport: egui::ViewportId::ROOT,
        },
        rx,
    )
}

#[test]
fn ai_colorize_session_loading_edges_wake_active_and_coalesced_subscribers() {
    for outcome in [
        LoadBoundaryOutcome::Success,
        LoadBoundaryOutcome::ProviderFailure,
        LoadBoundaryOutcome::ModelFailure,
        LoadBoundaryOutcome::Panic,
        LoadBoundaryOutcome::Shutdown,
    ] {
        let (entered, events) = mpsc::channel();
        let (resume, commands) = mpsc::channel();
        let service = SanaColorizeService::with_runner(
            Box::new(LoadBoundaryRunner {
                entered,
                resume: commands,
                outcome,
            }),
            None,
            Arc::new(AtomicUsize::new(0)),
            SANA_SESSION_IDLE_RELEASE,
        )
        .unwrap();
        service.set_admission(accepting());
        assert!(!service.is_loading_sessions());
        let (waker, wakes) = loading_observer(&service);
        let source = input(81);
        let first = service.submit(
            key(&source),
            source.clone(),
            AiColorizeTags::default(),
            Priority::Display,
            Some(waker),
        );
        events.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(service.is_loading_sessions());
        assert!(wakes.recv_timeout(Duration::from_secs(10)).unwrap());
        let (waker, sibling_wakes) = loading_observer(&service);
        let sibling = service.submit(
            key(&source),
            source,
            AiColorizeTags::default(),
            Priority::Background,
            Some(waker),
        );
        assert!(sibling_wakes.try_recv().is_err());
        if matches!(outcome, LoadBoundaryOutcome::Shutdown) {
            service.shutdown();
        }
        resume.send(()).unwrap();
        assert!(!wakes.recv_timeout(Duration::from_secs(10)).unwrap());
        assert!(!sibling_wakes.recv_timeout(Duration::from_secs(10)).unwrap());
        assert!(!service.is_loading_sessions());
        if matches!(outcome, LoadBoundaryOutcome::Success) {
            events.recv_timeout(Duration::from_secs(10)).unwrap();
            assert!(matches!(first.state(), TicketState::Waiting));
            resume.send(()).unwrap();
        }
        for ticket in [&first, &sibling] {
            let state = ticket.wait_blocking(&AtomicBool::new(false)).unwrap();
            match outcome {
                LoadBoundaryOutcome::Success => assert!(matches!(state, TicketState::Ready(_))),
                LoadBoundaryOutcome::ProviderFailure => assert!(matches!(
                    state,
                    TicketState::Cancelled(Admission::Closed(ClosedReason::DirectMlUnavailable(_)))
                )),
                LoadBoundaryOutcome::ModelFailure => {
                    assert!(matches!(state, TicketState::Failed(_)))
                }
                LoadBoundaryOutcome::Panic => assert!(matches!(
                    state,
                    TicketState::Cancelled(Admission::Closed(ClosedReason::WorkerStopped))
                )),
                LoadBoundaryOutcome::Shutdown => assert!(matches!(
                    state,
                    TicketState::Cancelled(Admission::Closed(ClosedReason::Shutdown))
                )),
            }
        }
        service.shutdown();
        let mut state = service
            .shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        while !state.worker_exited {
            state = service
                .shared
                .changed
                .wait(state)
                .unwrap_or_else(|e| e.into_inner());
        }
        assert!(!state.loading_sessions);
    }
}

fn accepting() -> Admission {
    Admission::Accepting(PathBuf::from(FIXTURE_MODEL_ROOT))
}

fn loaded() -> Event {
    Event::Loaded(PathBuf::from(FIXTURE_MODEL_ROOT))
}

enum Command {
    Finish,
    Fail,
    LoseDevice,
    Panic,
    Boundary(Sender<bool>),
}

#[derive(Debug, PartialEq, Eq)]
enum Event {
    Loaded(PathBuf),
    Released,
    Started(u8),
}

struct FakeRunner {
    commands: Receiver<Command>,
    events: Sender<Event>,
    fail_load: bool,
}

impl SanaRunner for FakeRunner {
    fn load_sessions(&mut self, model_dir: &Path) -> Result<(), SessionLoadError> {
        self.events
            .send(Event::Loaded(model_dir.to_owned()))
            .unwrap();
        if self.fail_load {
            Err(SessionLoadError::DirectMlUnavailable(
                "fake provider failure".into(),
            ))
        } else {
            Ok(())
        }
    }
    fn release_sessions(&mut self) {
        let _ = self.events.send(Event::Released);
    }
    fn infer(
        &mut self,
        input: &SanaInput,
        _tags: AiColorizeTags,
        cancelled: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AiColorizeResult>, SanaInferError> {
        self.events.send(Event::Started(input.luma[0])).unwrap();
        loop {
            match self.commands.recv().unwrap() {
                Command::Boundary(reply) => {
                    let stop = cancelled();
                    reply.send(stop).unwrap();
                    if stop {
                        return Ok(None);
                    }
                }
                Command::Finish => {
                    return Ok((!cancelled()).then(|| AiColorizeResult {
                        w: input.w,
                        h: input.h,
                        rgb: vec![input.luma[0]; input.w * input.h * 3],
                    }));
                }
                Command::Fail => {
                    return Err(SanaInferError {
                        reason: "fake inference failure".into(),
                        device_lost: false,
                    });
                }
                Command::LoseDevice => {
                    // Cancellation can be observed at a step boundary while
                    // the in-flight graph still returns a device-loss error.
                    let _ = cancelled();
                    return Err(SanaInferError {
                        reason: "fake device lost".into(),
                        device_lost: true,
                    });
                }
                Command::Panic => panic!("injected Sana runner panic"),
            }
        }
    }
    fn step_counts(&self) -> (usize, usize) {
        (12, 8)
    }
}

struct Harness {
    service: SanaColorizeService,
    commands: Sender<Command>,
    events: Receiver<Event>,
    activity: Arc<AtomicUsize>,
}

impl Harness {
    fn new(fail_load: bool) -> Self {
        Self::with_admission(fail_load, accepting())
    }

    fn with_admission(fail_load: bool, admission: Admission) -> Self {
        Self::with_config(fail_load, admission, SANA_SESSION_IDLE_RELEASE)
    }

    fn with_idle_release(idle_release: Duration) -> Self {
        Self::with_config(false, accepting(), idle_release)
    }

    fn with_config(fail_load: bool, admission: Admission, idle_release: Duration) -> Self {
        Self::with_kind(
            fail_load,
            admission,
            idle_release,
            AiColorizeInputKind::Sana,
        )
    }

    fn with_kind(
        fail_load: bool,
        admission: Admission,
        idle_release: Duration,
        kind: AiColorizeInputKind,
    ) -> Self {
        let (commands, rx) = mpsc::channel();
        let (tx, events) = mpsc::channel();
        let activity = Arc::new(AtomicUsize::new(0));
        let service = SanaColorizeService::with_runner_for_kind(
            Box::new(FakeRunner {
                commands: rx,
                events: tx,
                fail_load,
            }),
            None,
            Arc::clone(&activity),
            idle_release,
            kind,
        )
        .unwrap();
        service.set_admission(admission);
        Self {
            service,
            commands,
            events,
            activity,
        }
    }

    fn submit(&self, value: u8, priority: impl Into<SubscriptionPriority>) -> AiColorizeTicket {
        let mut source = (*input(value)).clone();
        source.kind = self.service.shared.kind;
        let input = Arc::new(source);
        let key = if input.kind == AiColorizeInputKind::Sana {
            key(&input)
        } else {
            self.service.key_for(&input, AiColorizeTags::default())
        };
        self.service
            .submit(key, input, AiColorizeTags::default(), priority, None)
    }

    fn expect(&self, event: Event) {
        assert_eq!(self.events.recv().unwrap(), event);
    }

    fn begin(&self, value: u8) -> AiColorizeTicket {
        let ticket = self.submit(value, Priority::Background);
        self.expect(loaded());
        self.expect(Event::Started(value));
        ticket
    }

    fn finish(&self, ticket: &AiColorizeTicket) -> Arc<AiColorizeResult> {
        self.commands.send(Command::Finish).unwrap();
        ready(ticket)
    }

    fn boundary(&self) -> bool {
        let (tx, rx) = mpsc::channel();
        self.commands.send(Command::Boundary(tx)).unwrap();
        rx.recv().unwrap()
    }
}

fn input(value: u8) -> Arc<SanaInput> {
    Arc::new(SanaInput {
        kind: crate::ai::sana_colorize::input::AiColorizeInputKind::Sana,
        w: 32,
        h: 32,
        luma: vec![value; 32 * 32],
        digest: [value; 32],
    })
}

fn key(input: &SanaInput) -> AiColorizeKey {
    AiColorizeKey::new(
        input,
        AiColorizeTags::default(),
        "sana-colorize-service-test",
    )
}

fn ready(ticket: &AiColorizeTicket) -> Arc<AiColorizeResult> {
    match ticket.wait_blocking(&AtomicBool::new(false)).unwrap() {
        TicketState::Ready(result) => result,
        state => panic!("expected Ready, got {state:?}"),
    }
}

#[test]
fn ai_colorize_terminal_timestamp_is_published_once_with_state() {
    let (_service, ticket) = test_ticket_for_test(TicketState::Waiting);
    assert!(matches!(ticket.state(), TicketState::Waiting));
    assert!(ticket.terminal_published_at().is_none());
    let before = Instant::now();
    let result = Arc::new(AiColorizeResult {
        w: 1,
        h: 1,
        rgb: vec![100; 3],
    });
    ticket.complete_for_test(TicketState::Ready(Arc::clone(&result)));
    let after = Instant::now();
    let published = ticket.terminal_published_at().expect("terminal time");
    assert!(published >= before && published <= after);
    ticket.complete_for_test(TicketState::Failed("late publisher".into()));
    assert_eq!(ticket.terminal_published_at(), Some(published));
    assert!(matches!(ticket.state(), TicketState::Ready(actual) if Arc::ptr_eq(&actual, &result)));
}

fn ai_colorize_executor_plan(
    service: Arc<SanaColorizeService>,
    input: Arc<SanaInput>,
) -> crate::final_composite::FinalCompositePlan {
    use crate::final_composite::{AiColorizeStage, AiColorizeWait, SanaInputSource};
    let mut params = crate::adjustment::AdjustParams::default();
    params.colorize.method = crate::colorize::ColorizeMethod::Ai;
    params.colorize.mode = crate::colorize::ColorizeMode::AllImages;
    let mut plan = crate::final_composite::build_final_composite_plan_without_ai(&params, None);
    plan.ai_colorize = AiColorizeStage::Run {
        compose: crate::ai::sana_colorize::compose::AiCompose::Chroma,
        input: SanaInputSource::Ready(input),
        tags: AiColorizeTags::default(),
        mix: 100,
        service,
        wait: AiColorizeWait::NonBlocking {
            priority: Priority::Background.into(),
            waker: None,
        },
    };
    plan
}

#[test]
fn ai_colorize_executor_memory_hit_and_immediate_failed_submit_are_terminal() {
    use crate::final_composite::{
        AiColorizeOutcome, FinalCompositeResult, execute_final_composite,
    };
    let (service, _) = test_ticket_for_test(TicketState::Waiting);
    let input = input(5);
    let key = AiColorizeKey::new(
        &input,
        AiColorizeTags::default(),
        crate::sana_colorize_addon::MODEL_ID,
    );
    let result = Arc::new(AiColorizeResult {
        w: 1,
        h: 1,
        rgb: vec![190, 40, 70],
    });
    memory_put(
        &mut service.shared.state.lock().unwrap(),
        key,
        Arc::clone(&result),
    );
    let base = Arc::new(egui::ColorImage::filled(
        [32, 32],
        egui::Color32::from_gray(110),
    ));
    let FinalCompositeResult::Ready {
        pixels,
        ai_colorize: AiColorizeOutcome::Applied(actual),
        ..
    } = execute_final_composite(
        Arc::clone(&base),
        ai_colorize_executor_plan(Arc::clone(&service), Arc::clone(&input)),
        &AtomicBool::new(false),
    )
    else {
        panic!("memory result applies immediately");
    };
    assert!(Arc::ptr_eq(&actual, &result));
    assert_eq!(
        pixels.pixels(),
        super::super::compose::compose(&base, &result, 100).pixels()
    );
    {
        let mut state = service.shared.state.lock().unwrap();
        state.memory.clear();
        state.failed.insert(key, "recorded model failure".into());
    }
    let FinalCompositeResult::Ready {
        pixels,
        ai_colorize: AiColorizeOutcome::Failed(reason),
        ..
    } = execute_final_composite(
        Arc::clone(&base),
        ai_colorize_executor_plan(service, input),
        &AtomicBool::new(false),
    )
    else {
        panic!("submit must observe immediate Failed");
    };
    assert_eq!(reason, "recorded model failure");
    assert!(Arc::ptr_eq(&pixels, &base));
}

#[test]
fn ai_colorize_executor_waiting_owns_the_shared_pre_tail_base() {
    use crate::final_composite::{
        AiColorizeOutcome, FinalCompositeResult, execute_final_composite,
    };
    let (commands, rx) = mpsc::channel();
    let (tx, events) = mpsc::channel();
    let service = Arc::new(
        SanaColorizeService::with_runner(
            Box::new(FakeRunner {
                commands: rx,
                events: tx,
                fail_load: false,
            }),
            None,
            Arc::new(AtomicUsize::new(0)),
            SANA_SESSION_IDLE_RELEASE,
        )
        .unwrap(),
    );
    service.set_admission(accepting());
    let base = Arc::new(egui::ColorImage::filled(
        [32, 32],
        egui::Color32::from_gray(100),
    ));
    let FinalCompositeResult::Ready {
        pixels,
        ai_colorize:
            AiColorizeOutcome::Pending {
                ticket,
                base: retained,
            },
        ..
    } = execute_final_composite(
        Arc::clone(&base),
        ai_colorize_executor_plan(Arc::clone(&service), input(6)),
        &AtomicBool::new(false),
    )
    else {
        panic!("inference is gated, so only Waiting is pending");
    };
    assert!(Arc::ptr_eq(&retained, &base));
    assert!(Arc::ptr_eq(&pixels, &retained));
    assert_eq!(events.recv().unwrap(), loaded());
    assert_eq!(events.recv().unwrap(), Event::Started(6));
    commands.send(Command::Finish).unwrap();
    let _ = ready(&ticket);
    assert!(ticket.terminal_published_at().is_some());
}

#[test]
fn ai_colorize_executor_disk_hit_applies_without_starting_inference() {
    use crate::final_composite::{
        AiColorizeOutcome, FinalCompositeResult, execute_final_composite,
    };
    let temp = tempfile::tempdir().unwrap();
    let input = input(7);
    let key = AiColorizeKey::new(
        &input,
        AiColorizeTags::default(),
        crate::sana_colorize_addon::MODEL_ID,
    );
    let disk = AiColorizeDiskCache::new(temp.path());
    let result = AiColorizeResult {
        w: 32,
        h: 32,
        rgb: [180, 40, 90].repeat(32 * 32),
    };
    disk.store(key, &result);
    let (_commands, rx) = mpsc::channel();
    let (tx, events) = mpsc::channel();
    let service = Arc::new(
        SanaColorizeService::with_runner(
            Box::new(FakeRunner {
                commands: rx,
                events: tx,
                fail_load: false,
            }),
            Some(disk),
            Arc::new(AtomicUsize::new(0)),
            SANA_SESSION_IDLE_RELEASE,
        )
        .unwrap(),
    );
    service.set_admission(accepting());
    let base = Arc::new(egui::ColorImage::filled(
        [32, 32],
        egui::Color32::from_gray(120),
    ));
    let FinalCompositeResult::Ready {
        pixels,
        ai_colorize: AiColorizeOutcome::Applied(actual),
        ..
    } = execute_final_composite(
        Arc::clone(&base),
        ai_colorize_executor_plan(Arc::clone(&service), input),
        &AtomicBool::new(false),
    )
    else {
        panic!("disk result applies immediately");
    };
    assert_eq!(*actual, result);
    assert_eq!(
        pixels.pixels(),
        super::super::compose::compose(&base, &result, 100).pixels()
    );
    assert!(service.lookup_memory(key).is_some());
    assert!(events.try_recv().is_err());
}

#[test]
fn ai_colorize_missing_install_later_loads_the_verified_pack_root() {
    use crate::addon::{AddonEvent, AddonKind, FileKind, ModelFile, ModelIndex};
    use crate::sana_colorize_addon::{
        InstallationState, LICENSE, MODEL_FILES, MODEL_ID, SanaColorizeAddon,
    };
    use sha2::{Digest, Sha256};

    let temp = tempfile::tempdir().unwrap();
    let addon_root = temp.path().join("addons/sana-colorize");
    let mut addon = SanaColorizeAddon::new(addon_root.clone());
    let context = egui::Context::default();
    let (completed, completion) = mpsc::channel();
    // Startup/scan request no progress repaints: the worker requests this only
    // after sending Complete. Observe every request without a poll/sleep loop.
    context.set_repaint_observer(move |_| {
        completed.send(()).unwrap();
    });
    addon.set_repaint_context(&context);

    let h = Harness::with_admission(false, Admission::Closed(ClosedReason::Checking));
    assert_eq!(h.service.revision(), 0);
    assert!(matches!(
        h.submit(150, Priority::Display).state(),
        TicketState::Rejected(Admission::Closed(ClosedReason::Checking))
    ));
    addon.request_scan().unwrap();
    completion.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(matches!(addon.poll(), Some(AddonEvent::StatusChanged)));
    assert_eq!(addon.snapshot().state, InstallationState::Missing);
    h.service
        .set_admission(Admission::Closed(ClosedReason::NotInstalled));
    assert!(matches!(
        h.submit(150, Priority::Display).state(),
        TicketState::Rejected(Admission::Closed(ClosedReason::NotInstalled))
    ));
    assert!(h.events.try_recv().is_err());

    // Write the installer layout using tiny fake payloads, then obtain the
    // pack path through the real add-on's validating scan and immutable snapshot.
    // No ORT session or real model is loaded by the fake service runner.
    let pack = addon_root.join("packs").join(MODEL_ID);
    std::fs::create_dir_all(&pack).unwrap();
    let body = b"fake Sana service pack";
    let files = MODEL_FILES
        .into_iter()
        .map(|name| (name, FileKind::Model))
        .chain([("LICENSE", FileKind::License), ("NOTICE", FileKind::Notice)])
        .map(|(name, kind)| {
            std::fs::write(pack.join(name), body).unwrap();
            ModelFile {
                name: name.into(),
                kind,
                bytes: body.len() as u64,
                sha256: format!("{:x}", Sha256::digest(body)),
                license: LICENSE.into(),
                parts: vec![],
            }
        })
        .collect();
    let index = ModelIndex {
        schema: 1,
        model_id: MODEL_ID.into(),
        files,
    };
    std::fs::write(
        pack.join(AddonKind::SanaColorize.index_name()),
        serde_json::to_vec(&index).unwrap(),
    )
    .unwrap();
    std::fs::write(pack.join("INSTALL_OK"), b"1\n").unwrap();
    std::fs::write(
        addon_root.join("active.json"),
        serde_json::to_vec(&serde_json::json!({"schema": 1, "model_id": MODEL_ID})).unwrap(),
    )
    .unwrap();
    addon.rescan().unwrap();
    completion.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(matches!(addon.poll(), Some(AddonEvent::StatusChanged)));
    let installed = addon
        .snapshot_source()
        .wait_ready(&AtomicBool::new(false))
        .unwrap();
    let InstallationState::Installed(models) = &installed.state else {
        panic!(
            "fake pack must pass add-on validation: {:?}",
            installed.state
        );
    };
    assert_eq!(models.root(), pack.as_path());
    assert_ne!(models.root(), addon_root.as_path());
    h.service
        .set_admission(Admission::Accepting(models.root().to_owned()));
    let revision = h.service.revision();
    h.service
        .set_admission(Admission::Accepting(models.root().to_owned()));
    assert_eq!(h.service.revision(), revision);
    let ticket = h.submit(150, Priority::Display);
    h.expect(Event::Loaded(pack));
    h.expect(Event::Started(150));
    h.finish(&ticket);
    h.service.shutdown();
    h.expect(Event::Released);
}

#[test]
fn ai_colorize_pack_root_change_cancels_old_work_and_releases_before_loading_new_pack() {
    ai_colorize_pack_root_change_cancels_old_work_and_releases_before_loading_new_pack_for_kind(
        AiColorizeInputKind::Sana,
    );
}

#[test]
fn light_v6_pack_root_change_cancels_old_work_and_releases_before_loading_new_pack() {
    ai_colorize_pack_root_change_cancels_old_work_and_releases_before_loading_new_pack_for_kind(
        AiColorizeInputKind::LightV6,
    );
}

fn ai_colorize_pack_root_change_cancels_old_work_and_releases_before_loading_new_pack_for_kind(
    kind: AiColorizeInputKind,
) {
    let first_pack = PathBuf::from("test-profile/addons/sana-colorize/packs/first");
    let second_pack = PathBuf::from("test-profile/addons/sana-colorize/packs/second");
    let third_pack = PathBuf::from("test-profile/addons/sana-colorize/packs/third");
    let h = Harness::with_kind(
        false,
        Admission::Accepting(first_pack.clone()),
        SANA_SESSION_IDLE_RELEASE,
        kind,
    );
    let active = h.submit(151, Priority::Display);
    h.expect(Event::Loaded(first_pack));
    h.expect(Event::Started(151));
    let queued = h.submit(152, Priority::Background);
    let revision = h.service.revision();
    let replacement = Admission::Accepting(second_pack.clone());
    h.service.set_admission(replacement.clone());
    assert_eq!(h.service.revision(), revision + 1);
    assert!(matches!(queued.state(), TicketState::Cancelled(reason) if reason == replacement));
    assert!(matches!(active.state(), TicketState::Waiting));
    assert!(h.events.try_recv().is_err()); // Live sessions remain until a boundary.
    let next = h.submit(153, Priority::Display);
    assert!(h.boundary());
    assert!(matches!(
        active.wait_blocking(&AtomicBool::new(false)).unwrap(),
        TicketState::Cancelled(reason) if reason == replacement
    ));
    h.expect(Event::Released);
    h.expect(Event::Loaded(second_pack.clone()));
    h.expect(Event::Started(153));
    h.finish(&next);
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));

    // Remote suspension keeps the same sessions. Resuming with the same pack
    // must start inference directly, with neither release nor another load.
    h.service
        .set_admission(Admission::Suspended(SuspensionReason::Remote));
    h.service.set_admission(Admission::Accepting(second_pack));
    let resumed = h.submit(154, Priority::Display);
    h.expect(Event::Started(154));
    h.finish(&resumed);
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));

    // An idle path change must also release, even before another request exists.
    h.service
        .set_admission(Admission::Accepting(third_pack.clone()));
    h.expect(Event::Released);
    let idle_replacement = h.submit(155, Priority::Display);
    h.expect(Event::Loaded(third_pack));
    h.expect(Event::Started(155));
    h.finish(&idle_replacement);
    h.service.shutdown();
    h.expect(Event::Released);
}

#[test]
fn sana_colorize_newest_display_then_background_fifo_and_shared_request() {
    let h = Harness::new(false);
    let first = h.begin(1);
    let bg1 = h.submit(2, Priority::Background);
    let bg2 = h.submit(3, Priority::Background);
    let display1 = h.submit(4, Priority::Display);
    let display2 = h.submit(5, Priority::Display);
    let shared = h.submit(5, Priority::Display);
    assert_eq!(display2.request_id, shared.request_id);
    assert_eq!(h.service.pending_count(), 5);
    h.finish(&first);
    for (value, ticket) in [(5, &display2), (4, &display1), (2, &bg1), (3, &bg2)] {
        h.expect(Event::Started(value));
        h.finish(ticket);
    }
    assert!(Arc::ptr_eq(&ready(&display2), &ready(&shared)));
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));
    assert_eq!(h.activity.load(Ordering::Acquire), 0);
}

#[test]
fn sana_colorize_active_coalescing_and_owner_upgrade_prioritizes_background() {
    let h = Harness::new(false);
    let first = h.begin(10);
    let active_join = h.submit(10, Priority::Display);
    assert_eq!(first.request_id, active_join.request_id);
    let older = h.submit(11, Priority::Background);
    let promoted = h.submit(12, Priority::Background);
    let display = h.submit(13, Priority::Display);
    promoted.priority().set(Priority::Display);
    h.finish(&first);
    for (value, ticket) in [(12, &promoted), (13, &display), (11, &older)] {
        h.expect(Event::Started(value));
        h.finish(ticket);
    }
    assert!(Arc::ptr_eq(&ready(&first), &ready(&active_join)));
}

#[test]
fn sana_colorize_display_submit_promotes_existing_background_request() {
    let h = Harness::new(false);
    let first = h.begin(1);
    let background = h.submit(2, Priority::Background);
    let display = h.submit(3, Priority::Display);
    let promoted = h.submit(2, Priority::Display);
    assert_eq!(background.request_id, promoted.request_id);
    h.finish(&first);
    h.expect(Event::Started(2));
    h.finish(&promoted);
    h.expect(Event::Started(3));
    h.finish(&display);
    ready(&background);
}

#[test]
fn sana_colorize_zero_subscribers_cancel_and_same_key_is_new_work() {
    let h = Harness::new(false);
    let first = h.begin(20);
    let old_id = first.request_id;
    drop(first);
    assert!(h.boundary());
    let replacement = h.submit(20, Priority::Display);
    assert_ne!(old_id, replacement.request_id);
    h.expect(Event::Started(20));
    h.finish(&replacement);
    let immediate = h.submit(20, Priority::Background);
    assert!(matches!(immediate.state(), TicketState::Ready(_)));
}

#[test]
fn sana_colorize_no_subscribers_before_boundary_cannot_be_revived_by_submit() {
    let h = Harness::new(false);
    let first = h.begin(21);
    let old_id = first.request_id;
    drop(first);
    let replacement = h.submit(21, Priority::Background);
    assert_ne!(old_id, replacement.request_id);
    assert!(h.boundary());
    h.expect(Event::Started(21));
    h.finish(&replacement);
}

#[test]
fn sana_colorize_abandoned_queued_request_is_discarded_without_runner() {
    let h = Harness::new(false);
    let first = h.begin(30);
    let abandoned = h.submit(31, Priority::Display);
    let old_id = abandoned.request_id;
    drop(abandoned);
    let replacement = h.submit(31, Priority::Background);
    assert_ne!(replacement.request_id, old_id);
    h.finish(&first);
    h.expect(Event::Started(31));
    h.finish(&replacement);
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));
    assert!(h.events.try_recv().is_err());
}

#[test]
fn sana_colorize_failed_key_is_recorded_for_process_lifetime() {
    let h = Harness::new(false);
    let first = h.begin(40);
    h.commands.send(Command::Fail).unwrap();
    let failed = first.wait_blocking(&AtomicBool::new(false)).unwrap();
    assert!(matches!(failed, TicketState::Failed(reason) if reason == "fake inference failure"));
    let again = h.submit(40, Priority::Display);
    assert!(matches!(again.state(), TicketState::Failed(_)));
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));
    assert_eq!(h.service.pending_count(), 0);
    assert!(h.events.try_recv().is_err());
}

#[test]
fn sana_colorize_admission_rejects_first_drains_then_waits_for_step_boundary() {
    let h = Harness::new(false);
    let first = h.begin(50);
    let queued = h.submit(51, Priority::Display);
    let remote = Admission::Suspended(SuspensionReason::Remote);
    h.service.set_admission(remote.clone());
    assert!(matches!(queued.state(), TicketState::Cancelled(reason) if reason == remote));
    assert!(matches!(first.state(), TicketState::Waiting));
    let late = h.submit(52, Priority::Display);
    assert!(matches!(late.state(), TicketState::Rejected(reason) if reason == remote));
    assert_eq!(h.service.pending_count(), 1);
    assert_eq!(h.activity.load(Ordering::Acquire), 1);
    assert!(h.boundary());
    assert!(matches!(
        first.wait_blocking(&AtomicBool::new(false)).unwrap(),
        TicketState::Cancelled(_)
    ));
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));
    assert_eq!(h.activity.load(Ordering::Acquire), 0);
}

#[test]
fn sana_colorize_revision_changes_even_when_admission_kind_returns() {
    let h = Harness::new(false);
    let revision = h.service.revision();
    h.service.set_admission(accepting());
    assert_eq!(h.service.revision(), revision);
    h.service
        .set_admission(Admission::Closed(ClosedReason::ModeRestricted));
    assert_eq!(h.service.revision(), revision + 1);
    h.service.set_admission(accepting());
    assert_eq!(h.service.revision(), revision + 2);
    h.service
        .set_admission(Admission::Suspended(SuspensionReason::Remote));
    h.service.set_admission(accepting());
    assert_eq!(h.service.revision(), revision + 4);
}

#[test]
fn sana_colorize_resume_before_cancel_boundary_does_not_reuse_old_ticket() {
    let h = Harness::new(false);
    let first = h.begin(55);
    h.service
        .set_admission(Admission::Suspended(SuspensionReason::Remote));
    h.service.set_admission(accepting());
    let again = h.submit(55, Priority::Display);
    assert_ne!(first.request_id, again.request_id);
    assert!(h.boundary());
    h.expect(Event::Started(55));
    h.finish(&again);
    assert!(matches!(first.state(), TicketState::Cancelled(_)));
}

#[test]
fn ai_colorize_export_lease_retains_sessions_before_submit_without_viewer() {
    // Every unprotected idle boundary would release immediately in this fixture.
    // Keeping the same load across pages therefore proves the lease is effective.
    let h = Harness::with_idle_release(Duration::ZERO);
    let lease = h.service.export_lease();
    let first = h.begin(130);
    h.finish(&first);
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));
    let second = h.submit(131, Priority::Background);
    h.expect(Event::Started(131)); // The first page's sessions were retained.
    h.finish(&second);
    drop(lease);
    h.expect(Event::Released);
}

#[test]
fn ai_colorize_export_leases_release_only_after_last_guard_and_active_boundary() {
    let h = Harness::with_idle_release(Duration::ZERO);
    let first_lease = h.service.export_lease();
    let last_lease = h.service.export_lease();
    let first = h.begin(132);
    h.finish(&first);
    drop(first_lease);
    assert_eq!(h.service.shared.state.lock().unwrap().export_leases, 1);
    let second = h.submit(133, Priority::Background);
    h.expect(Event::Started(133));
    drop(last_lease);
    assert!(!h.boundary()); // Lease return never cancels the active page.
    h.finish(&second);
    h.expect(Event::Released);
}

#[test]
fn ai_colorize_export_lease_return_keeps_unexpired_idle_sessions() {
    let h = Harness::new(false);
    let lease = h.service.export_lease();
    let first = h.begin(134);
    h.finish(&first);
    drop(lease);
    let second = h.submit(135, Priority::Background);
    h.expect(Event::Started(135));
    h.finish(&second);
    h.service.shutdown();
    h.expect(Event::Released);
}

#[test]
fn ai_colorize_export_lease_does_not_override_closed_or_changed_pack() {
    let h = Harness::new(false);
    let _lease = h.service.export_lease();
    let first = h.begin(136);
    h.finish(&first);
    h.service
        .set_admission(Admission::Closed(ClosedReason::ModeRestricted));
    h.expect(Event::Released);
    let second_root = PathBuf::from("ai-colorize-export-second-pack");
    h.service
        .set_admission(Admission::Accepting(second_root.clone()));
    let second = h.submit(137, Priority::Background);
    h.expect(Event::Loaded(second_root));
    h.expect(Event::Started(137));
    h.finish(&second);
    let third_root = PathBuf::from("ai-colorize-export-third-pack");
    h.service
        .set_admission(Admission::Accepting(third_root.clone()));
    h.expect(Event::Released);
    let third = h.submit(138, Priority::Background);
    h.expect(Event::Loaded(third_root));
    h.expect(Event::Started(138));
    h.finish(&third);
}

#[test]
fn ai_colorize_wait_admission_resolves_checking_to_one_terminal_snapshot() {
    for admission in [
        accepting(),
        Admission::Closed(ClosedReason::NotInstalled),
        Admission::Closed(ClosedReason::ModeRestricted),
        Admission::Closed(ClosedReason::RemovalPending),
        Admission::Suspended(SuspensionReason::Remote),
    ] {
        let h = Harness::with_admission(false, Admission::Closed(ClosedReason::Checking));
        std::thread::scope(|scope| {
            let (entered, waiting) = mpsc::channel();
            let waiter = scope.spawn(|| {
                let mut entered = Some(entered);
                h.service.wait_admission_with(&AtomicBool::new(false), || {
                    if let Some(entered) = entered.take() {
                        entered.send(()).unwrap();
                    }
                })
            });
            waiting.recv().unwrap();
            h.service.set_admission(admission.clone());
            let snapshot = waiter.join().unwrap().unwrap();
            assert_eq!(snapshot, (admission.clone(), 1));
            assert_eq!(snapshot, h.service.admission_snapshot());
        });
    }
}

#[test]
fn ai_colorize_wait_admission_cancel_is_local_and_precedes_ready_snapshot() {
    let h = Harness::with_admission(false, Admission::Closed(ClosedReason::Checking));
    let cancel = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let (entered, waiting) = mpsc::channel();
        let waiter = scope.spawn(|| {
            let mut entered = Some(entered);
            h.service.wait_admission_with(&cancel, || {
                if let Some(entered) = entered.take() {
                    entered.send(()).unwrap();
                }
            })
        });
        waiting.recv().unwrap();
        {
            let _state = h.service.shared.state.lock().unwrap();
            cancel.store(true, Ordering::Release);
            h.service.shared.changed.notify_all();
        }
        assert_eq!(waiter.join().unwrap(), Err(WaitCancelled));
    });
    assert_eq!(
        h.service.admission_snapshot(),
        (Admission::Closed(ClosedReason::Checking), 0)
    );
    h.service.set_admission(accepting());
    assert_eq!(
        h.service.wait_admission_blocking(&cancel),
        Err(WaitCancelled)
    );
    assert_eq!(
        h.service.wait_admission_blocking(&AtomicBool::new(false)),
        Ok((accepting(), 1))
    );
}

#[test]
fn ai_colorize_shutdown_stops_with_service_arc_and_export_lease_still_owned() {
    ai_colorize_shutdown_stops_with_service_arc_and_export_lease_still_owned_for_kind(
        AiColorizeInputKind::Sana,
    );
}

#[test]
fn light_v6_shutdown_stops_with_service_arc_and_export_lease_still_owned() {
    ai_colorize_shutdown_stops_with_service_arc_and_export_lease_still_owned_for_kind(
        AiColorizeInputKind::LightV6,
    );
}

fn ai_colorize_shutdown_stops_with_service_arc_and_export_lease_still_owned_for_kind(
    kind: AiColorizeInputKind,
) {
    let h = Harness::with_kind(false, accepting(), SANA_SESSION_IDLE_RELEASE, kind);
    let lease = h.service.export_lease();
    let active = h.begin(139);
    let queued = h.submit(140, Priority::Background);
    let service = Arc::new(h.service);
    let export_service = Arc::clone(&service);
    service.shutdown();
    let revision = service.revision();
    service.shutdown();
    assert_eq!(service.revision(), revision);
    assert!(matches!(
        queued.state(),
        TicketState::Cancelled(Admission::Closed(ClosedReason::Shutdown))
    ));
    let (tx, rx) = mpsc::channel();
    h.commands.send(Command::Boundary(tx)).unwrap();
    assert!(rx.recv().unwrap());
    assert!(matches!(
        active.wait_blocking(&AtomicBool::new(false)).unwrap(),
        TicketState::Cancelled(Admission::Closed(ClosedReason::Shutdown))
    ));
    assert_eq!(h.events.recv().unwrap(), Event::Released);
    let mut state = service.shared.state.lock().unwrap();
    while !state.worker_exited {
        state = service.shared.changed.wait(state).unwrap();
    }
    assert_eq!(state.export_leases, 1);
    assert_eq!(
        state.admission,
        Admission::Closed(ClosedReason::WorkerStopped)
    );
    drop(state);
    assert_eq!(h.activity.load(Ordering::Acquire), 0);
    let mut rejected_input = (*input(141)).clone();
    rejected_input.kind = kind;
    let rejected_input = Arc::new(rejected_input);
    assert!(matches!(
        export_service
            .submit(
                export_service.key_for(&rejected_input, AiColorizeTags::default()),
                rejected_input,
                AiColorizeTags::default(),
                Priority::Background,
                None
            )
            .state(),
        TicketState::Rejected(Admission::Closed(ClosedReason::WorkerStopped))
    ));
    drop(lease);
}

#[test]
fn ai_colorize_wait_admission_wakes_on_shutdown_while_checking() {
    let h = Harness::with_admission(false, Admission::Closed(ClosedReason::Checking));
    std::thread::scope(|scope| {
        let (entered, waiting) = mpsc::channel();
        let waiter = scope.spawn(|| {
            let mut entered = Some(entered);
            h.service.wait_admission_with(&AtomicBool::new(false), || {
                if let Some(entered) = entered.take() {
                    entered.send(()).unwrap();
                }
            })
        });
        waiting.recv().unwrap();
        h.service.shutdown();
        let (admission, revision) = waiter.join().unwrap().unwrap();
        assert!(matches!(
            admission,
            Admission::Closed(ClosedReason::Shutdown | ClosedReason::WorkerStopped)
        ));
        assert!(revision > 0);
    });
}

#[test]
fn ai_colorize_closed_releases_sessions_before_idle_deadline() {
    let h = Harness::new(false);
    let first = h.begin(62);
    h.finish(&first);
    h.service
        .set_admission(Admission::Closed(ClosedReason::RemovalPending));
    assert_eq!(
        h.events.recv_timeout(Duration::from_secs(2)).unwrap(),
        Event::Released
    );
    assert!(matches!(
        h.submit(62, Priority::Display).state(),
        TicketState::Rejected(_)
    ));
}

#[test]
fn sana_colorize_provider_failure_closes_and_cannot_be_reopened() {
    let h = Harness::new(true);
    let ticket = h.submit(70, Priority::Display);
    h.expect(loaded());
    assert!(matches!(
        ticket.wait_blocking(&AtomicBool::new(false)).unwrap(),
        TicketState::Cancelled(_)
    ));
    let unavailable = h.service.admission();
    assert!(
        matches!(&unavailable, Admission::Closed(ClosedReason::DirectMlUnavailable(reason)) if reason == "fake provider failure")
    );
    let revision = h.service.revision();
    h.service.set_admission(accepting());
    assert_eq!(h.service.admission(), unavailable);
    assert_eq!(h.service.revision(), revision);
    assert!(matches!(
        h.submit(71, Priority::Display).state(),
        TicketState::Rejected(_)
    ));
    assert!(h.events.try_recv().is_err());
}

#[test]
fn sana_colorize_model_load_failure_fails_key_without_closing_admission() {
    struct BrokenModel(Arc<AtomicUsize>);
    impl SanaRunner for BrokenModel {
        fn load_sessions(&mut self, _: &Path) -> Result<(), SessionLoadError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Err(SessionLoadError::Failed("bad graph".into()))
        }
        fn release_sessions(&mut self) {
            panic!("no completed sessions to release");
        }
        fn infer(
            &mut self,
            _: &SanaInput,
            _: AiColorizeTags,
            _: &mut dyn FnMut() -> bool,
        ) -> Result<Option<AiColorizeResult>, SanaInferError> {
            panic!("no inference after a failed load");
        }
    }
    let loads = Arc::new(AtomicUsize::new(0));
    let service = SanaColorizeService::with_runner(
        Box::new(BrokenModel(loads.clone())),
        None,
        Arc::new(AtomicUsize::new(0)),
        SANA_SESSION_IDLE_RELEASE,
    )
    .unwrap();
    service.set_admission(accepting());
    let source = input(72);
    let submit = || {
        service.submit(
            key(&source),
            source.clone(),
            AiColorizeTags::default(),
            Priority::Display,
            None,
        )
    };
    let ticket = submit();
    assert!(
        matches!(ticket.wait_blocking(&AtomicBool::new(false)).unwrap(), TicketState::Failed(reason) if reason == "bad graph")
    );
    assert!(matches!(submit().state(), TicketState::Failed(_)));
    assert_eq!(loads.load(Ordering::Relaxed), 1);
    assert_eq!(service.admission(), accepting());
}

#[test]
fn sana_colorize_ready_ticket_survives_memory_lru_eviction() {
    let h = Harness::new(false);
    let first = h.begin(80);
    let result = h.finish(&first);
    for value in 81..=145 {
        let ticket = h.submit(value, Priority::Background);
        h.expect(Event::Started(value));
        h.finish(&ticket);
    }
    // Inspect under the lock to distinguish eviction from a best-effort miss.
    assert!(
        !h.service
            .shared
            .state
            .lock()
            .unwrap()
            .memory
            .iter()
            .any(|(k, _)| *k == key(&input(80)))
    );
    assert!(Arc::ptr_eq(&result, &ready(&first)));
    assert_eq!(
        h.service.shared.state.lock().unwrap().memory.len(),
        MEMORY_CAPACITY
    );
}

#[test]
fn sana_colorize_lookup_memory_is_nonblocking_and_refreshes_lru() {
    let h = Harness::new(false);
    let first = h.begin(90);
    let result = h.finish(&first);
    let second = h.submit(91, Priority::Background);
    h.expect(Event::Started(91));
    h.finish(&second);
    // Started is sent from inside infer. The worker is now blocked on its
    // command channel and cannot race this test by reacquiring the queue lock.
    let parked = h.submit(92, Priority::Background);
    h.expect(Event::Started(92));
    {
        let _guard = h.service.shared.state.lock().unwrap();
        assert!(h.service.lookup_memory(key(&input(90))).is_none());
    }
    assert!(Arc::ptr_eq(
        &result,
        &h.service.lookup_memory(key(&input(90))).unwrap()
    ));
    assert_eq!(
        h.service
            .shared
            .state
            .lock()
            .unwrap()
            .memory
            .back()
            .unwrap()
            .0,
        key(&input(90))
    );
    h.finish(&parked);
}

#[test]
fn sana_colorize_worker_panic_cancels_all_tickets_closes_admission_and_releases_activity() {
    sana_colorize_worker_panic_cancels_all_tickets_closes_admission_and_releases_activity_for_kind(
        AiColorizeInputKind::Sana,
    );
}

#[test]
fn light_v6_worker_panic_cancels_all_tickets_closes_only_its_admission_and_releases_activity() {
    sana_colorize_worker_panic_cancels_all_tickets_closes_admission_and_releases_activity_for_kind(
        AiColorizeInputKind::LightV6,
    );
}

fn sana_colorize_worker_panic_cancels_all_tickets_closes_admission_and_releases_activity_for_kind(
    kind: AiColorizeInputKind,
) {
    let h = Harness::with_kind(false, accepting(), SANA_SESSION_IDLE_RELEASE, kind);
    let sibling_kind = if kind == AiColorizeInputKind::Sana {
        AiColorizeInputKind::LightV6
    } else {
        AiColorizeInputKind::Sana
    };
    let sibling = Harness::with_kind(false, accepting(), SANA_SESSION_IDLE_RELEASE, sibling_kind);
    let sibling_ticket = sibling.begin(119);
    let active = h.begin(120);
    let coalesced = h.submit(120, Priority::Display);
    let display = h.submit(121, Priority::Display);
    let background = h.submit(122, Priority::Background);
    assert_eq!(h.service.pending_count(), 3);
    assert_eq!(h.activity.load(Ordering::Acquire), 1);
    std::thread::scope(|scope| {
        let idle = scope.spawn(|| h.service.wait_idle_blocking(&AtomicBool::new(false)));
        h.commands.send(Command::Panic).unwrap();
        let closed = Admission::Closed(ClosedReason::WorkerStopped);
        for ticket in [&active, &coalesced, &display, &background] {
            assert!(
                matches!(ticket.wait_blocking(&AtomicBool::new(false)).unwrap(), TicketState::Cancelled(reason) if reason == closed)
            );
        }
        assert!(idle.join().unwrap());
    });
    let mut state = h.service.shared.state.lock().unwrap();
    while !state.worker_exited {
        state = h.service.shared.changed.wait(state).unwrap();
    }
    assert!(state.active.is_none());
    assert_eq!(
        state.admission,
        Admission::Closed(ClosedReason::WorkerStopped)
    );
    drop(state);
    assert_eq!(h.activity.load(Ordering::Acquire), 0);
    assert_eq!(h.service.pending_count(), 0);
    assert_eq!(sibling.service.admission(), accepting());
    sibling.finish(&sibling_ticket);
    let revision = h.service.revision();
    h.service.set_admission(accepting());
    assert_eq!(h.service.revision(), revision);
    assert!(matches!(
        h.submit(123, Priority::Display).state(),
        TicketState::Rejected(Admission::Closed(ClosedReason::WorkerStopped))
    ));
}

#[test]
fn sana_colorize_wait_blocking_cancel_is_local_to_subscriber() {
    let h = Harness::new(false);
    let first = h.begin(100);
    let sibling = h.submit(100, Priority::Background);
    let cancel = Arc::new(AtomicBool::new(false));
    let waiter_cancel = Arc::clone(&cancel);
    let waiter = first.clone();
    let (entered, waiting) = mpsc::channel();
    let join = std::thread::spawn(move || {
        let mut entered = Some(entered);
        waiter.wait_with(&waiter_cancel, || {
            if let Some(entered) = entered.take() {
                entered.send(()).unwrap();
            }
        })
    });
    waiting.recv().unwrap();
    {
        let _gate = first.slot.wait_gate.lock().unwrap();
        cancel.store(true, Ordering::Release);
        first.slot.changed.notify_all();
    }
    assert!(matches!(join.join().unwrap(), Err(WaitCancelled)));
    assert!(matches!(first.state(), TicketState::Waiting));
    assert!(!h.boundary());
    h.finish(&sibling);
    ready(&first);
}

#[test]
fn sana_colorize_drop_releases_waiters_and_worker_without_ui_join() {
    let h = Harness::new(false);
    let first = h.begin(110);
    let queued = h.submit(111, Priority::Background);
    let shared = Arc::clone(&h.service.shared);
    drop(h.service);
    assert!(matches!(queued.state(), TicketState::Cancelled(_)));
    let (tx, rx) = mpsc::channel();
    h.commands.send(Command::Boundary(tx)).unwrap();
    assert!(rx.recv().unwrap());
    assert!(matches!(
        first.wait_blocking(&AtomicBool::new(false)).unwrap(),
        TicketState::Cancelled(_)
    ));
    assert_eq!(h.events.recv().unwrap(), Event::Released);
    let mut state = shared.state.lock().unwrap();
    while !state.worker_exited {
        state = shared.changed.wait(state).unwrap();
    }
    assert_eq!(
        state.admission,
        Admission::Closed(ClosedReason::WorkerStopped)
    );
    assert!(state.active.is_none());
    assert_eq!(h.activity.load(Ordering::Acquire), 0);
}

#[path = "light_v6_service_tests.rs"]
mod light_v6_service_tests;
