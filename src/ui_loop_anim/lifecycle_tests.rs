use super::*;
use crate::app::root_lifecycle::RootCloseIntent;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc,
};

fn session(phase: LoopAnimPhase) -> LoopAnimSession {
    LoopAnimSession(Box::new(Session {
        phase,
        ui: super::tests::state(),
        underlay: [0; 3],
        uploaded_frame: None,
        autosave: None,
        origin: LoopAnimOrigin::New,
        export_options: Default::default(),
    }))
}

#[test]
fn loading_close_table_keeps_tray_owner_and_cancels_only_real_closes() {
    for (intent, tray_setting, controller, retained) in [
        (RootCloseIntent::WindowClose, true, true, true),
        (RootCloseIntent::WindowClose, true, false, false),
        (RootCloseIntent::WindowClose, false, true, false),
        (RootCloseIntent::WindowClose, false, false, false),
        (RootCloseIntent::TrayHide, false, false, false),
        (RootCloseIntent::TrayHide, true, false, false),
        (RootCloseIntent::TrayHide, false, true, false),
        (RootCloseIntent::TrayHide, true, true, true),
        (RootCloseIntent::ApplicationQuit, true, true, false),
        (RootCloseIntent::ApplicationQuit, false, false, false),
    ] {
        let mut app = super::tests::app();
        let ctx = egui::Context::default();
        app.settings.minimize_to_tray_on_close = tray_setting;
        app.tray_controller = controller.then(crate::tray::TrayController::controller_for_test);
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let lease = Arc::new(app.local_ai_activity_lease());
        let worker_lease = lease.clone(); // model the worker's independent ownership
        app.loop_anim = Some(session(LoopAnimPhase::Loading(Loading::Source {
            plan: LoadPlan::for_test(super::tests::document().source),
            job: source::SourceJob::controlled(rx, cancel.clone(), lease),
        })));
        assert_eq!(app.root_tray_hide_modal_owner(), Some("loop_anim"));
        assert!(!app.accept_loop_anim_root_close(&ctx, intent));
        assert_eq!(app.loop_anim.is_some(), retained, "{intent:?}");
        assert_eq!(cancel.load(Ordering::Acquire), !retained);
        if retained {
            app.close_loop_anim(LoopAnimCloseReason::User);
        }
        assert!(app.loop_anim_tail.is_none());
        assert!(cancel.load(Ordering::Acquire));
        assert!(!app.local_ai_remote_barrier_snapshot().is_quiesced());
        assert_eq!(app.loop_anim_target(Some(0), false), Ok(0));
        let _ = tx.send(Err("cancelled".into()));
        drop(worker_lease);
        assert!(app.local_ai_remote_barrier_snapshot().is_quiesced());
    }
}

#[test]
fn loading_root_close_uses_the_existing_modal_tray_policy() {
    for (quit, tray_quit) in [(false, false), (true, false), (true, true)] {
        let mut app = super::tests::app();
        let ctx = egui::Context::default();
        app.settings.minimize_to_tray_on_close = true;
        app.tray_controller = Some(if tray_quit {
            crate::tray::TrayController::quitting_controller_for_test()
        } else {
            crate::tray::TrayController::controller_for_test()
        });
        app.shutdown_requested
            .store(quit && !tray_quit, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        app.loop_anim = Some(session(LoopAnimPhase::Loading(Loading::Source {
            plan: LoadPlan::for_test(super::tests::document().source),
            job: source::SourceJob::controlled(
                rx,
                cancel.clone(),
                Arc::new(app.local_ai_activity_lease()),
            ),
        })));
        let mut input = egui::RawInput::default();
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .events
            .push(egui::ViewportEvent::Close);
        let mut out = ctx.run_pass(input, |ctx| app.service_root_lifecycle(ctx));
        out.textures_delta.clear();
        let commands = &out.viewport_output[&egui::ViewportId::ROOT].commands;
        assert_eq!(
            commands.contains(&egui::ViewportCommand::CancelClose),
            !quit
        );
        assert_eq!(app.loop_anim.is_some(), !quit);
        assert!(app.window_visible);
        assert_eq!(cancel.load(Ordering::Acquire), quit);
        let _ = tx.send(Err("finished".into()));
    }
}

#[test]
fn loading_escape_closes_without_adoption_and_cancels_source() {
    #[cfg(windows)]
    let _guard = crate::key_input::lock_test_input();
    let mut app = super::tests::app();
    let ctx = egui::Context::default();
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let mut modal = session(LoopAnimPhase::Loading(Loading::Source {
        plan: LoadPlan::for_test(super::tests::document().source),
        job: source::SourceJob::controlled(
            rx,
            cancel.clone(),
            Arc::new(app.local_ai_activity_lease()),
        ),
    }));
    let mut close = false;
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1093., 614.),
            )),
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ui| {
            let (requested, mask, _) = draw_session_with_input(
                ui.ctx(),
                &mut modal.0,
                Instant::now(),
                &crate::keymap::Keymap::default(),
                None,
                false,
                crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
            )
            .unwrap();
            close = requested;
            assert!(mask.is_none());
        },
    )
    .drop_without_applying_deltas();
    assert!(close);
    app.loop_anim = Some(modal);
    app.close_loop_anim(LoopAnimCloseReason::User);
    assert!(app.loop_anim.is_none());
    assert!(cancel.load(Ordering::Acquire));
    assert!(app.loop_anim_tail.is_none());
    let _ = tx.send(Err("cancelled".into()));
    app.poll_loop_anim_tail(&ctx);
    assert!(app.loop_anim_tail.is_none());
}

#[test]
fn loading_cancel_button_is_visible_and_clickable_at_small_screen_and_double_scale() {
    use egui_kittest::kittest::Queryable;
    #[cfg(windows)]
    let _guard = crate::key_input::lock_test_input();
    for scale in [1., 2.] {
        let app = super::tests::app();
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancelled = cancel.clone();
        let mut modal = session(LoopAnimPhase::Loading(Loading::Source {
            plan: LoadPlan::for_test(super::tests::document().source),
            job: source::SourceJob::controlled(rx, cancel, Arc::new(app.local_ai_activity_lease())),
        }));
        let size = egui::vec2(1093. / scale, 614. / scale);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(size)
            .build_ui(move |ui| {
                let (close, request, _) = draw_session_with_input(
                    ui.ctx(),
                    &mut modal.0,
                    Instant::now(),
                    &crate::keymap::Keymap::default(),
                    None,
                    false,
                    crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                )
                .unwrap();
                assert!(request.is_none());
                if close {
                    modal.0.cancel_jobs();
                }
            });
        let rect = harness.get_by_label("キャンセル").rect();
        assert!(egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(rect));
        assert_eq!(
            harness
                .get_all_by_role(egui::accesskit::Role::Button)
                .count(),
            1
        );
        harness.get_by_label("キャンセル").click();
        harness.run_steps(2);
        assert!(cancelled.load(Ordering::Acquire));
        tx.send(Err("cancelled".into())).unwrap();
    }
}

#[test]
fn page_edit_pending_and_remote_tail_expose_their_own_admission_reasons() {
    let mut app = super::tests::app();
    let owner = app.capture_page_edit_owner(0).unwrap();
    let (tx, rx) = mpsc::channel();
    app.local_adjust_segmentation_pending = Some(crate::app::LocalAdjustSegmentationPending {
        owner,
        fs_idx: 0,
        layer_idx: 0,
        document: Default::default(),
        cancel: Arc::new(AtomicBool::new(false)),
        rx,
    });
    assert_eq!(
        app.loop_anim_disabled_reason(Some(0), false).as_deref(),
        Some("マスクを作っています。終わってから開いてください")
    );
    drop(tx);
    app.local_adjust_segmentation_pending = None;
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    app.loop_anim = Some(session(LoopAnimPhase::Loading(Loading::Source {
        plan: LoadPlan::for_test(super::tests::document().source),
        job: source::SourceJob::controlled(
            rx,
            cancel.clone(),
            Arc::new(app.local_ai_activity_lease()),
        ),
    })));
    let ctx = egui::Context::default();
    let handle = crate::remote_ipc::session::SessionHandle::new();
    app.set_remote_session_handle(handle.clone());
    handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
        client_id: "loop-anim-tail".into(),
        peer: mimageviewer_ipc::SessionPeerInfo {
            connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
            device_name: None,
        },
    });
    app.service_remote_session(&ctx);
    assert!(app.loop_anim.is_none());
    assert!(app.loop_anim_tail.is_some());
    assert!(cancel.load(Ordering::Acquire));
    assert_eq!(
        app.loop_anim_disabled_reason(Some(0), false).as_deref(),
        Some("リモート接続中は使えません")
    );
    tx.send(Err("finished".into())).unwrap();
    app.poll_loop_anim_tail(&ctx);
    assert!(app.loop_anim_tail.is_none());
}

#[test]
fn mask_worker_lease_is_already_held_before_worker_entry_and_survives_cancel() {
    let active = Arc::new(AtomicUsize::new(0));
    let lease = Arc::new(crate::app::LocalAiActivityLease::new(active.clone()));
    assert_eq!(active.load(Ordering::Acquire), 1);
    let (entered_tx, entered_rx) = mpsc::channel();
    let (finish_tx, finish_rx) = mpsc::channel();
    let mut job = MaskJob::spawn(
        egui::Context::default(),
        Some(lease.clone()),
        move |cancel| {
            entered_tx.send(()).unwrap();
            finish_rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            assert!(cancel.load(Ordering::Acquire));
            Ok(local_adjust_core::LocalMask::Full)
        },
    )
    .unwrap();
    entered_rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    job.cancel();
    assert!(job.poll().is_none());
    assert_eq!(active.load(Ordering::Acquire), 1);
    finish_tx.send(()).unwrap();
    // Only the test waits; production polls the terminal without blocking.
    let deadline = Instant::now() + std::time::Duration::from_secs(10);
    while job.poll().is_none() {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(!job.pending());
    assert_eq!(
        active.load(Ordering::Acquire),
        1,
        "the owner retains the lease until harvest"
    );
    drop(lease);
    assert_eq!(active.load(Ordering::Acquire), 0);
}

#[test]
fn region_selection_changes_only_the_clicked_label_at_the_released_rounded_position() {
    let mut doc = super::tests::document();
    doc.work_size = [3, 1];
    doc.layers.truncate(1);
    doc.layers[0].mask.source =
        local_adjust_core::LocalMask::Segmentation(local_adjust_core::RegionMask {
            width: 3,
            height: 1,
            labels: Arc::new(vec![0, 1, 2]),
            selected: vec![false; 3],
        });
    assert!(mask::select_region(
        &mut doc,
        SlotId::Layer(1),
        [0.3, 0.],
        true
    ));
    assert!(!mask::select_region(
        &mut doc,
        SlotId::Layer(1),
        [0.3, 0.],
        true
    ));
    assert!(!mask::select_region(
        &mut doc,
        SlotId::Layer(1),
        [0., 0.],
        true
    ));
    let local_adjust_core::LocalMask::Segmentation(mask) = &doc.layers[0].mask.source else {
        unreachable!()
    };
    assert_eq!(mask.selected, vec![false, true, false]);
    assert!(mask::select_region(
        &mut doc,
        SlotId::Layer(1),
        [0.3, 0.],
        false
    ));
}

pub(super) mod gpu_tests {
    use super::*;
    use crate::egui037_stage4_gpu_tests::{FORMAT, OffscreenGpu};

    pub(in crate::ui_loop_anim) fn edit(gpu: &OffscreenGpu, ctx: &egui::Context) -> Editing {
        let source = Arc::new(egui::ColorImage::new(
            [64, 64],
            vec![egui::Color32::WHITE; 64 * 64],
        ));
        let mask_image =
            Arc::new(local_adjust_core::RgbaImageBuf::new(64, 64, vec![255; 64 * 64 * 4]).unwrap());
        let mut doc = super::super::tests::document();
        doc.layers.truncate(1);
        doc.work_size = [64, 64];
        doc.basis.composed_size = doc.work_size;
        doc.layers[0].mask.source = local_adjust_core::LocalMask::RasterVector(
            local_adjust_core::RasterVectorMask::empty(64, 64),
        );
        let resources = Arc::new(LoopAnimGpuSet::new(&gpu.device, &gpu.queue, &source).unwrap());
        Editing {
            doc: Arc::new(doc),
            revision: 0,
            worker: DeriveWorker::new(mask_image.clone(), ctx.clone()).unwrap(),
            uploads: UploadState::default(),
            preview: LoopAnimPreview::new(&gpu.device, resources.clone(), FORMAT),
            gpu: resources,
            source,
            mask_image,
            history: Default::default(),
            stroke: None,
            pending_previews: BTreeMap::new(),
            parameter_before: None,
            notice: String::new(),
            synced_rects: Vec::new(),
        }
    }

    pub(in crate::ui_loop_anim) fn begin_stroke(session: &mut Session) {
        let LoopAnimPhase::Editing(edit) = &mut session.phase else {
            unreachable!()
        };
        session.ui.canvas_mode = CanvasMode::Range;
        session.ui.mask.target = crate::app::LocalAdjustMaskEditTarget::Base;
        session.ui.mask.radius = 3.;
        let transform = CanvasTransform::fit(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(64., 64.)),
            [64, 64],
            1.,
            egui::Vec2::ZERO,
        );
        let mut stroke = mask::start(
            edit.doc.clone(),
            SlotId::Layer(1),
            &mut session.ui.mask,
            &edit.source,
            &transform,
            [0.2, 0.2],
        )
        .unwrap();
        mask::drag(
            &mut stroke,
            &session.ui.mask,
            &edit.source,
            [0.3, 0.3],
            egui::Modifiers::NONE,
        );
        assert!(stroke.changed);
        edit.stroke = Some(stroke);
    }

    fn assert_committed(session: &mut Session) {
        let LoopAnimPhase::Editing(edit) = &mut session.phase else {
            unreachable!()
        };
        assert!(edit.stroke.is_none());
        let local_adjust_core::LocalMask::RasterVector(mask) = &edit.doc.layers[0].mask.source
        else {
            unreachable!()
        };
        assert!(mask.alpha.iter().any(|v| *v > 0.));
        assert!(
            edit.history.undo(&mut edit.doc),
            "close commits one history entry before cancellation"
        );
        let local_adjust_core::LocalMask::RasterVector(mask) = &edit.doc.layers[0].mask.source
        else {
            unreachable!()
        };
        assert!(mask.alpha.iter().all(|v| *v == 0.));
        assert!(!edit.history.undo(&mut edit.doc));
    }

    #[test]
    fn editing_close_table_preserves_tray_stroke_and_commits_every_real_close() {
        let gpu = OffscreenGpu::new();
        let ctx = egui::Context::default();
        for (intent, tray, retained) in [
            (RootCloseIntent::WindowClose, true, true),
            (RootCloseIntent::TrayHide, false, false),
            (RootCloseIntent::TrayHide, true, true),
            (RootCloseIntent::WindowClose, false, false),
            (RootCloseIntent::ApplicationQuit, true, false),
        ] {
            let mut app = super::super::tests::app();
            app.settings.minimize_to_tray_on_close = tray;
            app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
            let mut editing = edit(&gpu, &ctx);
            let (terminal, cancel) = editing.worker.hold_for_test();
            let committed = editing.worker.observe_cancelled_request_for_test();
            let mut modal = session(LoopAnimPhase::Editing(editing));
            begin_stroke(&mut modal.0);
            app.loop_anim = Some(modal);
            if intent == RootCloseIntent::WindowClose {
                let mut input = egui::RawInput::default();
                input
                    .viewports
                    .entry(egui::ViewportId::ROOT)
                    .or_default()
                    .events
                    .push(egui::ViewportEvent::Close);
                let mut out = ctx.run_pass(input, |ctx| app.service_root_lifecycle(ctx));
                out.textures_delta.clear();
                assert_eq!(
                    out.viewport_output[&egui::ViewportId::ROOT]
                        .commands
                        .contains(&egui::ViewportCommand::CancelClose),
                    retained
                );
                assert!(app.window_visible);
            } else {
                assert!(!app.accept_loop_anim_root_close(&ctx, intent));
            }
            assert_eq!(app.loop_anim.is_some(), retained);
            assert_eq!(cancel.load(Ordering::Acquire), !retained);
            if retained {
                let LoopAnimPhase::Editing(edit) = &app.loop_anim.as_ref().unwrap().0.phase else {
                    unreachable!()
                };
                assert!(edit.stroke.is_some());
                assert_eq!(edit.revision, 0);
                app.close_loop_anim(LoopAnimCloseReason::User);
            }
            // The cancelled derivation request is the adopted doc. This observes
            // the real close boundary without retaining an ordinary closed session.
            let doc = committed
                .try_recv()
                .expect("stroke committed before worker cancellation");
            let local_adjust_core::LocalMask::RasterVector(mask) = &doc.layers[0].mask.source
            else {
                unreachable!()
            };
            assert!(mask.alpha.iter().any(|v| *v > 0.));
            assert!(committed.try_recv().is_err(), "one commit only");
            assert!(app.loop_anim_tail.is_none());
            terminal();
        }
    }

    #[test]
    fn remote_transfer_commits_stroke_and_keeps_vram_until_derivation_terminal() {
        let gpu = OffscreenGpu::new();
        let ctx = egui::Context::default();
        let mut app = super::super::tests::app();
        let mut editing = edit(&gpu, &ctx);
        let weak = Arc::downgrade(&editing.gpu);
        let (terminal, cancel) = editing.worker.hold_for_test();
        let mut modal = session(LoopAnimPhase::Editing(editing));
        begin_stroke(&mut modal.0);
        app.loop_anim = Some(modal);
        let before = app.loop_anim_vram_bytes();
        assert!(before > 0);
        app.close_loop_anim(LoopAnimCloseReason::RemoteAcquired);
        assert!(app.loop_anim.is_none());
        assert!(cancel.load(Ordering::Acquire));
        assert_eq!(app.loop_anim_vram_bytes(), before);
        assert_eq!(
            app.vram_accounting_snapshot()
                .subsystem_texels(crate::vram_budget::VramSubsystem::LoopAnimation)
                as u64,
            before.div_ceil(4),
        );
        assert!(weak.upgrade().is_some());
        assert_committed(&mut app.loop_anim_tail.as_mut().unwrap().0);
        assert_eq!(
            app.loop_anim_disabled_reason(Some(0), false).as_deref(),
            Some("前の処理を終わらせています")
        );
        terminal();
        app.poll_loop_anim_tail(&ctx);
        assert_eq!(app.loop_anim_vram_bytes(), 0);
        assert_eq!(
            app.vram_accounting_snapshot()
                .subsystem_texels(crate::vram_budget::VramSubsystem::LoopAnimation,),
            0
        );
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn mask_cancel_waits_for_terminal_discards_success_and_releases_lease() {
        let gpu = OffscreenGpu::new();
        let ctx = egui::Context::default();
        for cancelled in [false, true] {
            let mut app = super::super::tests::app();
            let editing = edit(&gpu, &ctx);
            let before = editing.doc.clone();
            let (tx, rx) = mpsc::channel();
            let cancel = Arc::new(AtomicBool::new(false));
            app.loop_anim = Some(session(LoopAnimPhase::MaskJobPending {
                kind: MaskJobKind::Subject,
                history: jobs::MaskJobHistory::Record,
                job: MaskJob::controlled(rx, cancel.clone()),
                lease: Some(Arc::new(app.local_ai_activity_lease())),
                edit: editing,
                slot: SlotId::Layer(1),
            }));
            assert!(!app.local_ai_remote_barrier_snapshot().is_quiesced());
            if cancelled {
                cancel.store(true, Ordering::Release);
            }
            let modal = &mut app.loop_anim.as_mut().unwrap().0;
            assert!(modal.poll_mask_job().is_none());
            assert!(matches!(modal.phase, LoopAnimPhase::MaskJobPending { .. }));
            tx.send(Ok(local_adjust_core::LocalMask::Full)).unwrap();
            assert!(modal.poll_mask_job().is_none());
            let LoopAnimPhase::Editing(edit) = &mut modal.phase else {
                unreachable!()
            };
            if cancelled {
                assert_eq!(*edit.doc, *before);
                assert!(!edit.history.undo(&mut edit.doc));
            } else {
                assert_eq!(
                    edit.doc.layers[0].mask.source,
                    local_adjust_core::LocalMask::Full
                );
                assert!(edit.history.undo(&mut edit.doc));
                assert_eq!(*edit.doc, *before);
                assert!(!edit.history.undo(&mut edit.doc));
            }
            assert!(app.local_ai_remote_barrier_snapshot().is_quiesced());
        }
    }

    #[test]
    fn mask_pending_close_table_cancels_only_real_closes_and_tail_holds_lease_and_gpu() {
        let gpu = OffscreenGpu::new();
        let ctx = egui::Context::default();
        for (intent, tray, retained) in [
            (RootCloseIntent::WindowClose, true, true),
            (RootCloseIntent::TrayHide, false, false),
            (RootCloseIntent::TrayHide, true, true),
            (RootCloseIntent::WindowClose, false, false),
            (RootCloseIntent::ApplicationQuit, true, false),
        ] {
            let mut app = super::super::tests::app();
            app.settings.minimize_to_tray_on_close = tray;
            app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
            let mut editing = edit(&gpu, &ctx);
            let weak = Arc::downgrade(&editing.gpu);
            let (derive_terminal, derive_cancel) = editing.worker.hold_for_test();
            let (tx, rx) = mpsc::channel();
            let cancel = Arc::new(AtomicBool::new(false));
            let lease = Arc::new(app.local_ai_activity_lease());
            let worker_lease = lease.clone();
            app.loop_anim = Some(session(LoopAnimPhase::MaskJobPending {
                kind: MaskJobKind::Subject,
                history: jobs::MaskJobHistory::Record,
                job: MaskJob::controlled(rx, cancel.clone()),
                lease: Some(lease),
                edit: editing,
                slot: SlotId::Layer(1),
            }));
            let bytes = app.loop_anim_vram_bytes();
            assert!(!app.accept_loop_anim_root_close(&ctx, intent));
            assert_eq!(app.loop_anim.is_some(), retained);
            assert_eq!(cancel.load(Ordering::Acquire), !retained);
            if retained {
                let handle = crate::remote_ipc::session::SessionHandle::new();
                app.set_remote_session_handle(handle.clone());
                handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
                    client_id: "loop-anim-pending-tail".into(),
                    peer: mimageviewer_ipc::SessionPeerInfo {
                        connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                        device_name: None,
                    },
                });
                app.service_remote_session(&ctx);
            }
            assert!(derive_cancel.load(Ordering::Acquire));
            assert!(!app.local_ai_remote_barrier_snapshot().is_quiesced());
            if !retained {
                // Ordinary shutdown does not keep a UI tail. Its worker's own
                // lease still spans all inference; no WGPU resources are sampled.
                assert!(app.loop_anim_tail.is_none());
                assert_eq!(app.loop_anim_vram_bytes(), 0);
                assert!(weak.upgrade().is_none());
                drop(worker_lease);
                let _ = tx.send(Ok(local_adjust_core::LocalMask::Full));
                derive_terminal();
                assert!(app.local_ai_remote_barrier_snapshot().is_quiesced());
                continue;
            }
            assert_eq!(app.loop_anim_vram_bytes(), bytes);
            drop(worker_lease); // the worker releases its Arc before its terminal
            tx.send(Ok(local_adjust_core::LocalMask::Full)).unwrap();
            app.poll_loop_anim_tail(&ctx);
            assert!(app.loop_anim_tail.is_some(), "derivation is still running");
            assert!(
                app.local_ai_remote_barrier_snapshot().is_quiesced(),
                "finished AI lease is released independently"
            );
            assert!(weak.upgrade().is_some());
            derive_terminal();
            app.poll_loop_anim_tail(&ctx);
            assert!(app.loop_anim_tail.is_none());
            assert!(weak.upgrade().is_none());
            assert_eq!(app.loop_anim_vram_bytes(), 0);
        }
    }

    #[test]
    fn subject_admission_acquires_lease_synchronously_and_failure_returns_to_editing() {
        let gpu = OffscreenGpu::new();
        let ctx = egui::Context::default();
        let mut app = super::super::tests::app();
        app.loop_anim = Some(session(LoopAnimPhase::Editing(edit(&gpu, &ctx))));
        app.subject_matte_path = None;
        app.start_loop_anim_mask_job(&ctx, MaskJobKind::Subject);
        assert!(matches!(
            app.loop_anim.as_ref().unwrap().0.phase,
            LoopAnimPhase::Editing(_)
        ));
        app.subject_matte_path = Some("C:/fixture/subject.onnx".into());
        app.ai_runtime_init = crate::ai::runtime::AiRuntimeInitOwner::failed_for_test(
            "controlled initialization failure",
        );
        app.start_loop_anim_mask_job(&ctx, MaskJobKind::Subject);
        assert!(matches!(
            app.loop_anim.as_ref().unwrap().0.phase,
            LoopAnimPhase::MaskJobPending { .. }
        ));
        assert!(!app.local_ai_remote_barrier_snapshot().is_quiesced());
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        let message = loop {
            if let Some(message) = app.loop_anim.as_mut().unwrap().0.poll_mask_job() {
                break message;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        };
        assert!(message.contains("controlled initialization failure"));
        assert!(matches!(
            app.loop_anim.as_ref().unwrap().0.phase,
            LoopAnimPhase::Editing(_)
        ));
        assert!(app.local_ai_remote_barrier_snapshot().is_quiesced());
    }

    #[test]
    fn region_admission_uses_no_ai_lease_and_applies_one_undo_step() {
        let gpu = OffscreenGpu::new();
        let ctx = egui::Context::default();
        let mut app = super::super::tests::app();
        app.loop_anim = Some(session(LoopAnimPhase::Editing(edit(&gpu, &ctx))));
        app.start_loop_anim_mask_job(&ctx, MaskJobKind::Regions);
        assert!(matches!(
            app.loop_anim.as_ref().unwrap().0.phase,
            LoopAnimPhase::MaskJobPending { lease: None, .. }
        ));
        assert!(app.local_ai_remote_barrier_snapshot().is_quiesced());
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let modal = &mut app.loop_anim.as_mut().unwrap().0;
            assert!(modal.poll_mask_job().is_none());
            if matches!(modal.phase, LoopAnimPhase::Editing(_)) {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        let LoopAnimPhase::Editing(edit) = &mut app.loop_anim.as_mut().unwrap().0.phase else {
            unreachable!()
        };
        assert!(matches!(
            edit.doc.layers[0].mask.source,
            local_adjust_core::LocalMask::Segmentation(_)
        ));
        assert!(edit.history.undo(&mut edit.doc));
        assert!(!edit.history.undo(&mut edit.doc));
    }

    #[test]
    fn pending_escape_cancels_child_and_does_not_close_or_handle_editing_keys() {
        #[cfg(windows)]
        let _guard = crate::key_input::lock_test_input();
        let gpu = OffscreenGpu::new();
        let ctx = egui::Context::default();
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut modal = session(LoopAnimPhase::MaskJobPending {
            kind: MaskJobKind::Regions,
            history: jobs::MaskJobHistory::Record,
            job: MaskJob::controlled(rx, cancel.clone()),
            lease: None,
            edit: edit(&gpu, &ctx),
            slot: SlotId::Layer(1),
        });
        // Cancellation belongs to the child even if the canvas maps Esc to a tool.
        let keymap = crate::keymap::Keymap::from_ini_str("[LocalAdjust]\nLaToolBrush = Esc\n");
        // A completion already waiting in this frame must still be discarded.
        tx.send(Ok(local_adjust_core::LocalMask::Full)).unwrap();
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| {
                let (close, request, _) = draw_session_with_input(
                    ui.ctx(),
                    &mut modal.0,
                    Instant::now(),
                    &keymap,
                    None,
                    true,
                    crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                )
                .unwrap();
                assert!(!close);
                assert!(request.is_none());
            },
        );
        output.textures_delta.clear();
        assert!(cancel.load(Ordering::Acquire));
        assert!(matches!(
            modal.0.phase,
            LoopAnimPhase::MaskJobPending { .. }
        ));
        assert!(modal.0.poll_mask_job().is_none());
        assert!(matches!(modal.0.phase, LoopAnimPhase::Editing(_)));
        let LoopAnimPhase::Editing(edit) = &modal.0.phase else {
            unreachable!()
        };
        assert!(matches!(
            edit.doc.layers[0].mask.source,
            local_adjust_core::LocalMask::RasterVector(_)
        ));
    }
}
