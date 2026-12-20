//! Exercise the shared service with a second model, reusing its fake runner.
use super::*;
use crate::ai::sana_colorize::input::AiColorizeInputKind;

fn harness(
    kind: AiColorizeInputKind,
    disk: Option<AiColorizeDiskCache>,
    fail_load: bool,
) -> Harness {
    let (commands, rx) = mpsc::channel();
    let (tx, events) = mpsc::channel();
    let activity = Arc::new(AtomicUsize::new(0));
    let service = SanaColorizeService::with_runner_for_kind(
        Box::new(FakeRunner {
            commands: rx,
            events: tx,
            fail_load,
        }),
        disk,
        Arc::clone(&activity),
        SANA_SESSION_IDLE_RELEASE,
        kind,
    )
    .unwrap();
    service.set_admission(accepting());
    Harness {
        service,
        commands,
        events,
        activity,
    }
}

fn source(value: u8, kind: AiColorizeInputKind) -> Arc<SanaInput> {
    Arc::new(SanaInput::from_edit_result_with_kind(
        &egui::ColorImage::filled([1, 1], egui::Color32::from_gray(value)),
        kind,
    ))
}

fn submit(h: &Harness, value: u8, priority: Priority) -> AiColorizeTicket {
    let input = source(value, AiColorizeInputKind::LightV6);
    h.service.submit(
        h.service.key_for(&input, AiColorizeTags::default()),
        input,
        AiColorizeTags::default(),
        priority,
        None,
    )
}

fn begin(h: &Harness, value: u8) -> AiColorizeTicket {
    let ticket = submit(h, value, Priority::Background);
    h.expect(loaded());
    h.expect(Event::Started(value));
    ticket
}

#[test]
#[should_panic(expected = "input belongs to this model")]
fn light_v6_service_submit_rejects_mismatched_input_kind() {
    let h = harness(AiColorizeInputKind::LightV6, None, false);
    let input = source(1, AiColorizeInputKind::Sana);
    h.service.submit(
        key(&input),
        input,
        AiColorizeTags::default(),
        Priority::Display,
        None,
    );
}

#[test]
fn light_v6_service_records_model_and_backend_during_load_and_inference() {
    use crate::previous_run_diagnostics::{checkpoint::DiagnosticModel, test_support};
    struct ReportingRunner {
        runner: LoadBoundaryRunner,
        backend: DiagnosticBackend,
    }
    impl SanaRunner for ReportingRunner {
        fn diagnostic_backend(&self) -> DiagnosticBackend {
            self.backend
        }
        fn load_sessions(&mut self, root: &Path) -> Result<(), SessionLoadError> {
            self.runner.load_sessions(root)
        }
        fn release_sessions(&mut self) {
            self.runner.release_sessions();
        }
        fn infer(
            &mut self,
            input: &SanaInput,
            tags: AiColorizeTags,
            cancelled: &mut dyn FnMut() -> bool,
        ) -> Result<Option<AiColorizeResult>, SanaInferError> {
            self.runner.infer(input, tags, cancelled)
        }
    }
    for backend in [DiagnosticBackend::Cpu, DiagnosticBackend::DirectMl] {
        let (entered, events) = mpsc::channel();
        let (resume, commands) = mpsc::channel();
        let publisher = test_support::publisher();
        let service = SanaColorizeService::with_runner_for_kind(
            Box::new(ReportingRunner {
                backend,
                runner: LoadBoundaryRunner {
                    entered,
                    resume: commands,
                    outcome: LoadBoundaryOutcome::Success,
                },
            }),
            None,
            Arc::new(AtomicUsize::new(0)),
            SANA_SESSION_IDLE_RELEASE,
            AiColorizeInputKind::LightV6,
        )
        .unwrap();
        service.install_diagnostic_checkpoint(publisher.clone());
        service.set_admission(accepting());
        let input = source(73, AiColorizeInputKind::LightV6);
        let ticket = service.submit(
            service.key_for(&input, AiColorizeTags::default()),
            input,
            AiColorizeTags::default(),
            Priority::Display,
            None,
        );
        for stage in [JobStage::ModelLoad, JobStage::Inference] {
            events.recv_timeout(Duration::from_secs(10)).unwrap();
            let jobs = publisher.jobs_for_test();
            assert_eq!(jobs.len(), 1);
            assert_eq!(
                jobs[0].0.inference_model,
                Some(DiagnosticModel::LightV6Colorize)
            );
            assert_eq!(jobs[0].1.stage, stage);
            assert_eq!(jobs[0].1.backend, Some(backend));
            resume.send(()).unwrap();
        }
        ready(&ticket);
        assert!(service.wait_idle_blocking(&AtomicBool::new(false)));
    }
}

#[test]
fn light_v6_service_coalesces_and_orders_display_before_background() {
    let h = harness(AiColorizeInputKind::LightV6, None, false);
    let first = begin(&h, 1);
    let joined = submit(&h, 1, Priority::Display);
    assert_eq!(first.request_id, joined.request_id);
    let background = submit(&h, 2, Priority::Background);
    let display = submit(&h, 3, Priority::Display);
    h.finish(&first);
    assert!(Arc::ptr_eq(&ready(&first), &ready(&joined)));
    h.expect(Event::Started(3));
    h.finish(&display);
    h.expect(Event::Started(2));
    h.finish(&background);
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));
    assert_eq!(h.activity.load(Ordering::Acquire), 0);
}

#[test]
fn light_v6_service_last_subscriber_cancels_and_same_key_starts_new_work() {
    let h = harness(AiColorizeInputKind::LightV6, None, false);
    let first = begin(&h, 20);
    let old_id = first.request_id;
    drop(first);
    assert!(h.boundary());
    let replacement = submit(&h, 20, Priority::Display);
    assert_ne!(old_id, replacement.request_id);
    h.expect(Event::Started(20));
    h.finish(&replacement);
    let cached = submit(&h, 20, Priority::Background);
    assert!(matches!(cached.state(), TicketState::Ready(_)));
    assert!(Arc::ptr_eq(&ready(&replacement), &ready(&cached)));
}

#[test]
fn light_v6_service_failure_is_recorded_without_reinference() {
    let h = harness(AiColorizeInputKind::LightV6, None, false);
    let first = begin(&h, 40);
    h.commands.send(Command::Fail).unwrap();
    assert!(matches!(
        first.wait_blocking(&AtomicBool::new(false)).unwrap(),
        TicketState::Failed(reason) if reason == "fake inference failure"
    ));
    assert!(matches!(
        submit(&h, 40, Priority::Display).state(),
        TicketState::Failed(_)
    ));
    assert_eq!(h.service.admission(), accepting());
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));
    assert!(h.events.try_recv().is_err());
}

#[test]
fn light_v6_service_provider_failure_closes_without_cpu_retry() {
    let h = harness(AiColorizeInputKind::LightV6, None, true);
    let first = submit(&h, 70, Priority::Display);
    h.expect(loaded());
    assert!(matches!(
        first.wait_blocking(&AtomicBool::new(false)).unwrap(),
        TicketState::Cancelled(_)
    ));
    let unavailable = h.service.admission();
    assert!(matches!(
        &unavailable,
        Admission::Closed(ClosedReason::DirectMlUnavailable(_))
    ));
    h.service.set_admission(accepting());
    assert_eq!(h.service.admission(), unavailable);
    assert!(matches!(
        submit(&h, 71, Priority::Display).state(),
        TicketState::Rejected(_)
    ));
    assert!(h.events.try_recv().is_err());
}

#[test]
fn light_v6_service_suspension_drains_queue_and_cancels_at_boundary() {
    let h = harness(AiColorizeInputKind::LightV6, None, false);
    let active = begin(&h, 50);
    let queued = submit(&h, 51, Priority::Display);
    let remote = Admission::Suspended(SuspensionReason::Remote);
    h.service.set_admission(remote.clone());
    assert!(matches!(queued.state(), TicketState::Cancelled(reason) if reason == remote));
    assert!(
        matches!(submit(&h, 52, Priority::Display).state(), TicketState::Rejected(reason) if reason == remote)
    );
    assert!(matches!(active.state(), TicketState::Waiting));
    assert!(h.boundary());
    assert!(matches!(
        active.wait_blocking(&AtomicBool::new(false)).unwrap(),
        TicketState::Cancelled(_)
    ));
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));
    assert_eq!(h.activity.load(Ordering::Acquire), 0);
}

#[test]
fn light_v6_service_model_load_failure_fails_key_without_closing_admission() {
    let (entered, events) = mpsc::channel();
    let (resume, commands) = mpsc::channel();
    let service = SanaColorizeService::with_runner_for_kind(
        Box::new(LoadBoundaryRunner {
            entered,
            resume: commands,
            outcome: LoadBoundaryOutcome::ModelFailure,
        }),
        None,
        Arc::new(AtomicUsize::new(0)),
        SANA_SESSION_IDLE_RELEASE,
        AiColorizeInputKind::LightV6,
    )
    .unwrap();
    service.set_admission(accepting());
    let input = source(72, AiColorizeInputKind::LightV6);
    let key = service.key_for(&input, AiColorizeTags::default());
    let submit = || {
        service.submit(
            key,
            input.clone(),
            AiColorizeTags::default(),
            Priority::Display,
            None,
        )
    };
    let ticket = submit();
    events.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(service.is_loading_sessions());
    resume.send(()).unwrap();
    assert!(
        matches!(ticket.wait_blocking(&AtomicBool::new(false)).unwrap(), TicketState::Failed(reason) if reason == "fake model failure")
    );
    assert!(matches!(submit().state(), TicketState::Failed(_)));
    assert_eq!(service.admission(), accepting());
    assert!(service.wait_idle_blocking(&AtomicBool::new(false)));
    assert!(!service.is_loading_sessions());
    assert!(events.try_recv().is_err());
}

#[test]
fn light_v6_service_ready_ticket_survives_lru_eviction() {
    let h = harness(AiColorizeInputKind::LightV6, None, false);
    let first = begin(&h, 80);
    let result = h.finish(&first);
    let first_key = h.service.key_for(
        &source(80, AiColorizeInputKind::LightV6),
        AiColorizeTags::default(),
    );
    for value in 81..=145 {
        let ticket = submit(&h, value, Priority::Background);
        h.expect(Event::Started(value));
        h.finish(&ticket);
    }
    let state = h.service.shared.state.lock().unwrap();
    assert_eq!(state.memory.len(), MEMORY_CAPACITY);
    assert!(!state.memory.iter().any(|(key, _)| *key == first_key));
    drop(state);
    assert!(Arc::ptr_eq(&result, &ready(&first)));
}

#[test]
fn light_v6_service_and_sana_share_disk_but_keep_keys_lru_and_admission_independent() {
    let temp = tempfile::tempdir().unwrap();
    let disk = || Some(AiColorizeDiskCache::new(temp.path()));
    let sana = harness(AiColorizeInputKind::Sana, disk(), false);
    let v6 = harness(AiColorizeInputKind::LightV6, disk(), false);
    let sana_input = source(96, AiColorizeInputKind::Sana);
    let v6_input = source(96, AiColorizeInputKind::LightV6);
    let tags = AiColorizeTags::default();
    let sana_key = sana.service.key_for(&sana_input, tags);
    let v6_key = v6.service.key_for(&v6_input, tags);
    assert_ne!(sana_key, v6_key);
    assert_eq!(
        sana_key,
        AiColorizeKey::new(&sana_input, tags, crate::sana_colorize_addon::MODEL_ID)
    );
    assert_eq!(
        v6_key,
        AiColorizeKey::new(&v6_input, tags, crate::light_v6_colorize_addon::MODEL_ID)
    );
    let sana_ticket =
        sana.service
            .submit(sana_key, sana_input.clone(), tags, Priority::Display, None);
    let v6_ticket = v6
        .service
        .submit(v6_key, v6_input.clone(), tags, Priority::Display, None);
    sana.expect(loaded());
    sana.expect(Event::Started(96));
    v6.expect(loaded());
    v6.expect(Event::Started(96));
    let sana_result = sana.finish(&sana_ticket);
    let v6_result = v6.finish(&v6_ticket);
    assert!(sana.service.wait_idle_blocking(&AtomicBool::new(false)));
    assert!(v6.service.wait_idle_blocking(&AtomicBool::new(false)));
    let shared_disk = AiColorizeDiskCache::new(temp.path());
    assert_eq!(shared_disk.lookup(sana_key).unwrap(), *sana_result);
    assert_eq!(shared_disk.lookup(v6_key).unwrap(), *v6_result);
    assert!(sana.service.lookup_memory(v6_key).is_none());
    assert!(v6.service.lookup_memory(sana_key).is_none());

    // Evict only V6's entry. The sibling's LRU and ticket remain unchanged.
    for value in 100..=164 {
        let key = v6
            .service
            .key_for(&source(value, AiColorizeInputKind::LightV6), tags);
        v6.service.seed_memory_for_test(key, v6_result.clone());
    }
    assert!(v6.service.lookup_memory(v6_key).is_none());
    assert!(Arc::ptr_eq(
        &sana.service.lookup_memory(sana_key).unwrap(),
        &sana_result
    ));
    let sana_revision = sana.service.revision();
    v6.service
        .set_admission(Admission::Suspended(SuspensionReason::Remote));
    assert_eq!(sana.service.admission(), accepting());
    assert_eq!(sana.service.revision(), sana_revision);

    // A fresh service has no memory or sessions: both entries must come from
    // the common disk without loading either model or invoking its runner.
    for (kind, input, key, expected) in [
        (AiColorizeInputKind::Sana, sana_input, sana_key, sana_result),
        (AiColorizeInputKind::LightV6, v6_input, v6_key, v6_result),
    ] {
        let fresh = harness(kind, disk(), false);
        let ticket = fresh
            .service
            .submit(key, input, tags, Priority::Display, None);
        assert_eq!(*ready(&ticket), *expected);
        assert!(fresh.service.wait_idle_blocking(&AtomicBool::new(false)));
        assert!(fresh.events.try_recv().is_err());
    }
}
