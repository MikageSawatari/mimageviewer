//! Admission and Remote barriers progress through App logic without a UI pass.
use super::*;
use crate::ai::sana_colorize::key::AiColorizeKey;
use crate::ai::sana_colorize::service::{gated_service_for_test, test_ticket_for_test};
use crate::sana_colorize_addon::{InstallationState, Snapshot};

/// Reconciliation observes a deterministic adapter result on this test thread;
/// restoring on unwind keeps nested fixtures and the global probe independent.
struct DirectMlAvailable(Option<bool>);

impl DirectMlAvailable {
    fn new() -> Self {
        Self(AI_COLORIZE_DIRECTML_UNAVAILABLE_OVERRIDE.with(|value| value.replace(Some(false))))
    }
}

impl Drop for DirectMlAvailable {
    fn drop(&mut self) {
        AI_COLORIZE_DIRECTML_UNAVAILABLE_OVERRIDE.with(|value| value.set(self.0));
    }
}

fn hidden_app(ctx: &egui::Context) -> crate::app::AppTestEnvForTest {
    let mut app = crate::app::final_prepare::tests::app(ctx);
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    app.settings.minimize_to_tray_on_close = false;
    app.window_visible = false;
    app.fullscreen_idx = None;
    app.association_prewarm_generation = Some(app.items_generation);
    app
}

fn request_input(value: u8) -> Arc<SanaInput> {
    Arc::new(SanaInput {
        kind: crate::ai::sana_colorize::input::AiColorizeInputKind::Sana,
        w: 32,
        h: 32,
        luma: vec![value; 32 * 32],
        digest: [value; 32],
    })
}

fn request(service: &SanaColorizeService, value: u8, priority: Priority) -> AiColorizeTicket {
    let input = request_input(value);
    service.submit(
        AiColorizeKey::new(
            &input,
            Default::default(),
            crate::sana_colorize_addon::MODEL_ID,
        ),
        input,
        Default::default(),
        priority,
        None,
    )
}

#[test]
fn ai_colorize_hidden_logic_receives_pack_completion_and_settles_admission_without_ui() {
    let _adapter = DirectMlAvailable::new();
    for installation in [
        InstallationState::Missing,
        Snapshot::installed_for_test(1).state,
    ] {
        let ctx = egui::Context::default();
        let mut app = hidden_app(&ctx);
        let (service, _) = test_ticket_for_test(TicketState::Waiting);
        service.set_admission(Admission::Closed(ClosedReason::Checking));
        assert!(
            app.sana_colorize
                .service
                .set(Ok(Arc::clone(&service)))
                .is_ok()
        );
        let before = service.revision();
        assert!(matches!(
            app.sana_colorize_addon.snapshot().state,
            InstallationState::Checking
        ));
        app.sana_colorize_addon
            .queue_completion_for_test(installation.clone());
        assert!(matches!(
            app.sana_colorize_addon.snapshot().state,
            InstallationState::Checking
        ));
        assert_eq!(
            service.admission(),
            Admission::Closed(ClosedReason::Checking)
        );

        let mut frame = eframe::Frame::_new_kittest();
        let mut output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            eframe::App::logic(&mut *app, ctx, &mut frame);
        });
        // No renderer applies the pass's texture deltas in this test.
        output.textures_delta.clear();

        assert_eq!(app.sana_colorize_addon.snapshot().state, installation);
        let expected = derive_admission(
            crate::settings::AiFeatureMode::HighQuality,
            &installation,
            false,
            false,
            &Admission::Closed(ClosedReason::Checking),
        );
        assert_eq!(service.admission_snapshot(), (expected.clone(), before + 1));
        assert_eq!(
            service.wait_admission_blocking(&AtomicBool::new(false)),
            Ok((expected, before + 1)),
        );
        assert!(!app.window_visible);
    }
}

#[test]
fn ai_colorize_remote_acquire_boundary_rejects_worker_submit_prepared_before_barrier() {
    let _adapter = DirectMlAvailable::new();
    let ctx = egui::Context::default();
    let mut app = hidden_app(&ctx);
    let installed = Snapshot::installed_for_test(1);
    app.sana_colorize_addon
        .set_state_for_test(installed.state.clone());
    let (service, _) = test_ticket_for_test(TicketState::Waiting);
    assert!(
        app.sana_colorize
            .service
            .set(Ok(Arc::clone(&service)))
            .is_ok()
    );
    let session = crate::remote_ipc::session::SessionHandle::new();
    app.set_remote_session_handle(session.clone());
    let worker_service = Arc::clone(&service);
    let (prepared, input_prepared) = mpsc::channel();
    let (allow_submit, after_barrier) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let input = request_input(201);
        let key = AiColorizeKey::new(
            &input,
            Default::default(),
            crate::sana_colorize_addon::MODEL_ID,
        );
        prepared.send(()).unwrap();
        after_barrier.recv_timeout(Duration::from_secs(10)).unwrap();
        worker_service.submit(key, input, Default::default(), Priority::Background, None)
    });
    input_prepared
        .recv_timeout(Duration::from_secs(10))
        .unwrap();
    let response = session.acquire(mimageviewer_ipc::SessionAcquireRequest {
        client_id: "ai-colorize-delayed-submit".into(),
        peer: mimageviewer_ipc::SessionPeerInfo {
            connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
            device_name: Some("test".into()),
        },
    });
    assert_eq!(response.status, mimageviewer_ipc::SessionStatus::Active);
    assert!(app.remote_session_blocks_local_control());
    assert!(matches!(service.admission(), Admission::Accepting(_)));

    app.begin_local_ai_remote_barrier(&ctx);
    assert_eq!(
        service.admission(),
        Admission::Suspended(SuspensionReason::Remote)
    );
    assert!(app.local_ai_remote_barrier_snapshot().is_quiesced());
    allow_submit.send(()).unwrap();
    let late = worker.join().unwrap();
    assert!(matches!(
        late.state(),
        TicketState::Rejected(Admission::Suspended(SuspensionReason::Remote))
    ));
    assert_eq!(service.pending_count(), 0);
    assert!(app.local_ai_remote_barrier_snapshot().is_quiesced());
}

#[test]
fn ai_colorize_app_remote_barrier_counts_active_and_both_queue_lanes_until_boundary() {
    let _adapter = DirectMlAvailable::new();
    let ctx = egui::Context::default();
    let mut app = hidden_app(&ctx);
    let installed = Snapshot::installed_for_test(1);
    app.sana_colorize_addon
        .set_state_for_test(installed.state.clone());
    let (service, entered, resume) = gated_service_for_test();
    let InstallationState::Installed(models) = &installed.state else {
        unreachable!()
    };
    service.set_admission(Admission::Accepting(models.root().to_owned()));
    assert!(
        app.sana_colorize
            .service
            .set(Ok(Arc::clone(&service)))
            .is_ok()
    );
    let active = request(&service, 202, Priority::Background);
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    let background = request(&service, 203, Priority::Background);
    let display = request(&service, 204, Priority::Display);
    assert_eq!(service.pending_count(), 3);
    let before = app.local_ai_remote_barrier_snapshot();
    assert_eq!(
        before.local_ai_activity, 0,
        "only the service queue blocks this fixture"
    );
    assert_eq!(before.sana_colorize_pending, 3);
    assert!(!before.is_quiesced());
    assert_eq!(before.blocker_summary(), "sana_colorize_pending=3");

    service.set_admission(Admission::Suspended(SuspensionReason::Remote));
    for ticket in [&background, &display] {
        assert!(matches!(
            ticket.state(),
            TicketState::Cancelled(Admission::Suspended(SuspensionReason::Remote))
        ));
    }
    let stopping = app.local_ai_remote_barrier_snapshot();
    assert_eq!(stopping.sana_colorize_pending, 1);
    assert!(!stopping.is_quiesced());
    assert_eq!(stopping.blocker_summary(), "sana_colorize_pending=1");
    resume.send(()).unwrap();
    assert!(matches!(
        active.wait_blocking(&AtomicBool::new(false)).unwrap(),
        TicketState::Cancelled(Admission::Suspended(SuspensionReason::Remote))
    ));
    assert!(service.wait_idle_blocking(&AtomicBool::new(false)));
    let idle = app.local_ai_remote_barrier_snapshot();
    assert_eq!(idle.sana_colorize_pending, 0);
    assert!(idle.is_quiesced());
    assert_eq!(idle.blocker_summary(), "none");
}
