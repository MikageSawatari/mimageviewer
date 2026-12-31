use super::*;
use crate::loop_anim::{draft_writer::LoopAnimDraftProcessOwner, store};
fn session(phase: LoopAnimPhase) -> Session {
    Session {
        phase,
        ui: super::tests::state(),
        underlay: [0; 3],
        uploaded_frame: None,
        autosave: None,
        origin: LoopAnimOrigin::New,
        export_options: Default::default(),
    }
}
pub(in crate::ui_loop_anim) fn prepare_file(
    app: &mut crate::app::AppTestEnvForTest,
) -> LoopAnimDoc {
    app.settings.bake_stage_export_batch = crate::bake_stage::BakeStage::Edits;
    let path = app.tmp.path().join("material.png");
    image::RgbaImage::from_pixel(8, 8, image::Rgba([40, 80, 120, 255]))
        .save(&path)
        .unwrap();
    app.items = vec![GridItem::Image(path.clone())];
    app.visible_indices = vec![0];
    store::test_doc(&path)
}
#[test]
fn c2_pending_draft_writer_refuses_delete_and_rename_before_any_worker() {
    let mut app = super::tests::app();
    let doc = Arc::new(prepare_file(&mut app));
    let (mut owner, release) = LoopAnimDraftProcessOwner::paused(crate::data_dir::get());
    let writer = owner.client();
    writer
        .save(
            opening::source_key(&doc.source),
            doc,
            Arc::new(std::sync::atomic::AtomicBool::new(false)),
        )
        .unwrap();
    app.loop_anim_draft_writer = Some(writer);
    let ctx = egui::Context::default();
    assert!(!app.admit_rename_migration_source_change(&ctx));
    assert!(app.rename_migration_writers_busy());
    let target =
        crate::ui_dialogs::context_menu::DeleteTarget::from_grid_item(&app.items[0]).unwrap();
    app.start_delete_files_with(&ctx, vec![target], |_, _, _, _| {
        panic!("delete worker must not start while drafts are pending")
    });
    assert!(app.delete_pending.is_none());
    assert_eq!(
        app.fs_feedback_toast.as_ref().unwrap().0,
        "ループアニメーションの保存が終わるまでお待ちください"
    );
    ctx.begin_pass(Default::default());
    app.open_loop_anim(&ctx, Some(0), false);
    assert!(
        matches!(
            app.loop_anim.as_ref().unwrap().0.phase,
            LoopAnimPhase::Reading { .. }
        ),
        "opening is allowed while the writer has pending work"
    );
    app.close_loop_anim(LoopAnimCloseReason::User);
    ctx.end_pass().drop_without_applying_deltas();
    release.send(()).unwrap();
    owner.shutdown_and_join();
    assert!(!app.rename_migration_writers_busy());
}
#[test]
fn c2_reading_and_choose_draft_close_all_reasons_without_autosave_or_ai_lease() {
    for reason in [
        LoopAnimCloseReason::User,
        LoopAnimCloseReason::AppExit,
        LoopAnimCloseReason::RemoteAcquired,
        LoopAnimCloseReason::LoadFailed,
    ] {
        let mut app = super::tests::app();
        let doc = prepare_file(&mut app);
        let data = crate::data_dir::get();
        let (mut owner, release) = LoopAnimDraftProcessOwner::paused(data.clone());
        app.loop_anim_draft_writer = Some(owner.client());
        let ctx = egui::Context::default();
        ctx.begin_pass(Default::default());
        app.open_loop_anim(&ctx, Some(0), false);
        assert!(matches!(
            app.loop_anim.as_ref().unwrap().0.phase,
            LoopAnimPhase::Reading { .. }
        ));
        assert!(app.local_ai_remote_barrier_snapshot().is_quiesced());
        app.close_loop_anim(reason);
        release.send(()).unwrap();
        owner.shutdown_and_join();
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while app.loop_anim_tail.is_some() {
            app.poll_loop_anim_tail(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(
            store::read_draft(&data, &opening::source_key(&doc.source), doc.source.clone())
                .unwrap()
                .is_none()
        );
        let plan = LoadPlan::for_test(doc.source.clone());
        app.loop_anim = Some(LoopAnimSession(Box::new(session(
            LoopAnimPhase::ChooseDraft {
                plan,
                reason: "bad draft".into(),
            },
        ))));
        app.close_loop_anim(reason);
        assert!(app.loop_anim.is_none());
        assert!(!data.join("loop_animation.db").exists());
        ctx.end_pass().drop_without_applying_deltas();
    }
}
#[test]
fn c2_draft_json_rejects_source_even_null_and_rejects_preflight_limits() {
    let tmp = tempfile::tempdir().unwrap();
    let doc = store::test_doc(&tmp.path().join("a.png"));
    let json = doc.to_draft_json().unwrap();
    assert!(LoopAnimDoc::from_draft_json(&json, doc.source.clone()).is_ok());
    let mut malformed: serde_json::Value = serde_json::from_str(&json).unwrap();
    malformed["source"] = serde_json::Value::Null;
    assert!(LoopAnimDoc::from_draft_json(&malformed.to_string(), doc.source.clone()).is_err());
    assert!(
        LoopAnimDoc::from_draft_json(&json.replace("[8,8]", "[2561,8]"), doc.source.clone())
            .is_err()
    );
    let mut malformed: serde_json::Value = serde_json::from_str(&json).unwrap();
    malformed["period_s"] = serde_json::json!(0);
    assert!(LoopAnimDoc::from_draft_json(&malformed.to_string(), doc.source).is_err());
}

#[test]
fn c2_reading_and_choose_draft_follow_root_close_and_tray_policy() {
    use crate::app::root_lifecycle::RootCloseIntent;
    for choose in [false, true] {
        for (intent, tray, retained) in [
            (RootCloseIntent::WindowClose, true, true),
            (RootCloseIntent::WindowClose, false, false),
            (RootCloseIntent::ApplicationQuit, true, false),
            (RootCloseIntent::TrayHide, false, false),
            (RootCloseIntent::TrayHide, true, true),
        ] {
            let mut app = super::tests::app();
            let doc = prepare_file(&mut app);
            let data = crate::data_dir::get();
            let (mut owner, release) = LoopAnimDraftProcessOwner::paused(data.clone());
            app.loop_anim_draft_writer = Some(owner.client());
            app.settings.minimize_to_tray_on_close = tray;
            app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
            let ctx = egui::Context::default();
            ctx.begin_pass(Default::default());
            if choose {
                app.loop_anim = Some(LoopAnimSession(Box::new(session(
                    LoopAnimPhase::ChooseDraft {
                        plan: LoadPlan::for_test(doc.source),
                        reason: "invalid draft".into(),
                    },
                ))));
            } else {
                app.open_loop_anim(&ctx, Some(0), false);
            }
            assert_eq!(app.root_tray_hide_modal_owner(), Some("loop_anim"));
            assert!(!app.accept_loop_anim_root_close(&ctx, intent));
            assert_eq!(
                app.loop_anim.is_some(),
                retained,
                "{intent:?} choose={choose}"
            );
            assert!(app.local_ai_remote_barrier_snapshot().is_quiesced());
            app.close_loop_anim(LoopAnimCloseReason::User);
            release.send(()).unwrap();
            owner.shutdown_and_join();
            assert!(!data.join("loop_animation.db").exists());
            ctx.end_pass().drop_without_applying_deltas();
        }
    }
}

#[test]
fn c2_corrupt_draft_esc_preserves_row_and_missing_material_never_adopts() {
    let mut app = super::tests::app();
    let doc = prepare_file(&mut app);
    let data = crate::data_dir::get();
    let key = opening::source_key(&doc.source);
    store::save_draft(&data, &key, &doc).unwrap();
    let conn = rusqlite::Connection::open(data.join("loop_animation.db")).unwrap();
    conn.execute("UPDATE loop_anim_drafts SET doc='{}'", [])
        .unwrap();
    drop(conn);
    let mut owner = LoopAnimDraftProcessOwner::start(data.clone()).unwrap();
    app.loop_anim_draft_writer = Some(owner.client());
    let ctx = egui::Context::default();
    ctx.begin_pass(Default::default());
    app.open_loop_anim(&ctx, Some(0), false);
    ctx.end_pass().drop_without_applying_deltas();
    let mut modal = app.loop_anim.take().unwrap();
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    while matches!(modal.0.phase, LoopAnimPhase::Reading { .. }) {
        app.poll_loop_anim_open(&mut modal.0, &ctx);
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(matches!(modal.0.phase, LoopAnimPhase::ChooseDraft { .. }));
    assert!(modal.0.autosave.is_none());
    assert!(app.local_ai_remote_barrier_snapshot().is_quiesced());
    #[cfg(windows)]
    crate::key_input::arm_test_synthetic_input(0xE1094, egui::ViewportId::ROOT);
    let mut close = false;
    ctx.run_ui(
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
            let outcome = draw_session_with_input(
                ui.ctx(),
                &mut modal.0,
                Instant::now(),
                &crate::keymap::Keymap::default(),
                None,
                false,
                crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
            )
            .unwrap();
            close = outcome.0;
        },
    )
    .drop_without_applying_deltas();
    assert!(close);
    app.loop_anim = Some(modal);
    app.close_loop_anim(LoopAnimCloseReason::User);
    let conn = rusqlite::Connection::open(data.join("loop_animation.db")).unwrap();
    assert_eq!(
        conn.query_row("SELECT doc FROM loop_anim_drafts", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "{}"
    );
    drop(conn);
    if let CombineSourceRef::File { path } = &doc.source.source {
        std::fs::remove_file(path).unwrap();
    }
    let request = OpenRequest {
        source: doc.source,
        index: Some(0),
        long_edge: 1280,
    };
    let job = ReadJob::spawn(owner.client(), &request, ctx.clone(), 0).unwrap();
    let error = job
        .rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap()
        .err()
        .unwrap();
    assert_eq!(error, "元の画像が見つかりません");
    owner.shutdown_and_join();
}

#[test]
fn c2_database_read_failure_closes_instead_of_offering_discard() {
    let mut app = super::tests::app();
    let doc = prepare_file(&mut app);
    let data = crate::data_dir::get();
    let path = data.join("loop_animation.db");
    std::fs::write(&path, b"not a database").unwrap();
    let mut owner = LoopAnimDraftProcessOwner::start(data.clone()).unwrap();
    let request = OpenRequest {
        source: doc.source,
        index: Some(0),
        long_edge: 1280,
    };
    let job = ReadJob::spawn(owner.client(), &request, egui::Context::default(), 0).unwrap();
    assert!(
        job.rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap()
            .is_err()
    );
    owner.shutdown_and_join();
    assert_eq!(std::fs::read(path).unwrap(), b"not a database");
}

#[test]
fn c2_aspect_comparison_includes_exact_one_percent_boundary() {
    assert!(opening::aspect_matches([101, 100], [1, 1]));
    assert!(opening::aspect_matches([99, 100], [1, 1]));
    assert!(!opening::aspect_matches([102, 100], [1, 1]));
    assert!(!opening::aspect_matches([98, 100], [1, 1]));
    assert!(!opening::aspect_matches([0, 0], [1, 1]));
    assert!(opening::aspect_matches([u32::MAX, u32::MAX], [2560, 2560]));
}

#[test]
fn c2_absent_source_uses_the_shared_resolver_then_materializes_on_worker() {
    let mut app = super::tests::app();
    let doc = prepare_file(&mut app);
    let data = crate::data_dir::get();
    app.items.clear();
    app.visible_indices.clear();
    let mut owner = LoopAnimDraftProcessOwner::start(data.clone()).unwrap();
    let writer = owner.client();
    app.loop_anim_draft_writer = Some(writer.clone());
    let request = OpenRequest {
        source: doc.source.clone(),
        index: None,
        long_edge: 1280,
    };
    let ctx = egui::Context::default();
    let job = ReadJob::spawn(writer, &request, ctx.clone(), 0).unwrap();
    let mut modal = session(LoopAnimPhase::Reading {
        request: ReadRequest::New(request),
        job,
    });
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    while matches!(modal.phase, LoopAnimPhase::Reading { .. }) {
        app.poll_loop_anim_open(&mut modal, &ctx);
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    let LoopAnimPhase::Loading(Loading::Source { job, .. }) = &modal.phase else {
        panic!("absent source must use Loading")
    };
    assert!(!app.local_ai_remote_barrier_snapshot().is_quiesced());
    let (prepared, source) = job
        .rx
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap()
        .unwrap();
    assert_eq!(prepared.image.resolution(), [8, 8]);
    assert_eq!(source.source, doc.source.source);
    drop(modal);
    owner.shutdown_and_join();
    assert!(app.local_ai_remote_barrier_snapshot().is_quiesced());
    assert!(!data.join("loop_animation.db").exists());
}

pub(super) mod gpu_tests {
    use super::super::canvas_tests::gpu_tests::{editing, render_state};
    use super::*;
    fn tick(app: &mut App, ctx: &egui::Context) {
        ctx.run_ui(Default::default(), |ui| app.draw_loop_anim(ui.ctx()))
            .drop_without_applying_deltas();
    }
    pub(in crate::ui_loop_anim) fn wait_phase(
        app: &mut App,
        ctx: &egui::Context,
        ready: impl Fn(&LoopAnimPhase) -> bool,
    ) {
        let deadline = Instant::now() + std::time::Duration::from_secs(30);
        loop {
            tick(app, ctx);
            if app.loop_anim.as_ref().is_some_and(|s| ready(&s.0.phase)) {
                break;
            }
            assert!(app.loop_anim.is_some(), "opening failed before adoption");
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
    }
    #[test]
    fn c2_actual_open_adopts_draft_fixed_size_updates_basis_without_rewriting_unchanged_work() {
        let render = render_state();
        let mut app = super::super::tests::app();
        let mut doc = prepare_file(&mut app);
        doc.work_size = [4, 4];
        doc.period_s = 5.;
        let data = crate::data_dir::get();
        let key = opening::source_key(&doc.source);
        store::save_draft(&data, &key, &doc).unwrap();
        let mut owner = LoopAnimDraftProcessOwner::start(data.clone()).unwrap();
        app.loop_anim_draft_writer = Some(owner.client());
        app.wgpu_render_state = Some(render);
        let ctx = egui::Context::default();
        ctx.begin_pass(Default::default());
        app.open_loop_anim(&ctx, Some(0), false);
        ctx.end_pass().drop_without_applying_deltas();
        wait_phase(&mut app, &ctx, |p| matches!(p, LoopAnimPhase::Editing(_)));
        let LoopAnimPhase::Editing(edit) = &app.loop_anim.as_ref().unwrap().0.phase else {
            unreachable!()
        };
        assert_eq!(edit.doc.work_size, [4, 4]);
        assert_eq!(edit.doc.period_s, 5.);
        assert!(matches!(
            app.loop_anim.as_ref().unwrap().0.ui.playback,
            Playback::Playing { position: 0., .. }
        ));
        assert_ne!(edit.doc.basis.composed_hash, 7);
        assert!(!edit.notice.is_empty());
        assert_eq!(
            app.loop_anim
                .as_ref()
                .unwrap()
                .0
                .autosave
                .as_ref()
                .unwrap()
                .written,
            edit.revision
        );
        app.close_loop_anim(LoopAnimCloseReason::User);
        owner.shutdown_and_join();
        assert_eq!(
            store::read_draft(&data, &key, doc.source.clone())
                .unwrap()
                .unwrap()
                .basis
                .composed_hash,
            7,
            "basis replacement alone does not make the draft dirty"
        );
    }
    #[test]
    fn c2_bad_aspect_requires_choose_draft_and_discard_is_saved_only_after_adoption() {
        let render = render_state();
        let mut app = super::super::tests::app();
        let mut doc = prepare_file(&mut app);
        doc.work_size = [8, 4];
        doc.basis.composed_size = [8, 4];
        let data = crate::data_dir::get();
        let key = opening::source_key(&doc.source);
        store::save_draft(&data, &key, &doc).unwrap();
        let mut owner = LoopAnimDraftProcessOwner::start(data.clone()).unwrap();
        app.loop_anim_draft_writer = Some(owner.client());
        app.wgpu_render_state = Some(render);
        let ctx = egui::Context::default();
        ctx.begin_pass(Default::default());
        app.open_loop_anim(&ctx, Some(0), false);
        ctx.end_pass().drop_without_applying_deltas();
        wait_phase(&mut app, &ctx, |p| {
            matches!(p, LoopAnimPhase::ChooseDraft { .. })
        });
        assert!(app.loop_anim.as_ref().unwrap().0.autosave.is_none());
        assert!(matches!(
            app.loop_anim.as_ref().unwrap().0.ui.playback,
            Playback::Paused(0.)
        ));
        let mut modal = app.loop_anim.take().unwrap();
        let LoopAnimPhase::ChooseDraft { plan, .. } = &modal.0.phase else {
            unreachable!()
        };
        let opening::Snapshot::Ready(snapshot) = &plan.snapshot else {
            panic!("aspect comparison must use the captured saved-edit snapshot")
        };
        let snapshot = snapshot.clone();
        app.apply_loop_anim_modal_action(&mut modal.0, ModalAction::DiscardDraft, &ctx);
        let LoopAnimPhase::Loading(Loading::Source { plan, .. }) = &modal.0.phase else {
            unreachable!()
        };
        let opening::Snapshot::Ready(reused) = &plan.snapshot else {
            unreachable!()
        };
        assert!(Arc::ptr_eq(&snapshot, reused), "capture only once per open");
        app.loop_anim = Some(modal);
        wait_phase(&mut app, &ctx, |p| matches!(p, LoopAnimPhase::Editing(_)));
        let LoopAnimPhase::Editing(edit) = &app.loop_anim.as_ref().unwrap().0.phase else {
            unreachable!()
        };
        assert_eq!(edit.revision, 1);
        assert_eq!(edit.doc.work_size, [8, 8]);
        assert!(matches!(
            app.loop_anim.as_ref().unwrap().0.ui.playback,
            Playback::Playing { position: 0., .. }
        ));
        app.close_loop_anim(LoopAnimCloseReason::User);
        owner.shutdown_and_join();
        assert_eq!(
            store::read_draft(&data, &key, doc.source)
                .unwrap()
                .unwrap()
                .work_size,
            [8, 8]
        );
    }
    #[test]
    fn c2_reset_confirmation_cancel_and_undo_preserve_autosave_contract() {
        let render = render_state();
        let mut app = super::super::tests::app();
        let mut doc = prepare_file(&mut app);
        doc.period_s = 7.;
        let ctx = egui::Context::default();
        let mut modal = session(LoopAnimPhase::Editing(editing(
            &render,
            &ctx,
            doc.clone(),
            egui::ColorImage::new([8, 8], vec![egui::Color32::WHITE; 64]),
        )));
        app.apply_loop_anim_modal_action(&mut modal, ModalAction::AskReset, &ctx);
        assert!(matches!(modal.phase, LoopAnimPhase::ConfirmReset(_)));
        app.apply_loop_anim_modal_action(&mut modal, ModalAction::CancelReset, &ctx);
        let LoopAnimPhase::Editing(edit) = &modal.phase else {
            unreachable!()
        };
        assert_eq!(edit.doc.period_s, 7.);
        assert_eq!(edit.revision, 0);
        app.apply_loop_anim_modal_action(&mut modal, ModalAction::AskReset, &ctx);
        #[cfg(windows)]
        crate::key_input::arm_test_synthetic_input(0xE1094, egui::ViewportId::ROOT);
        let mut action = ModalAction::None;
        ctx.run_ui(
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
                let (close, request, outcome) = draw_session_with_input(
                    ui.ctx(),
                    &mut modal,
                    Instant::now(),
                    &crate::keymap::Keymap::default(),
                    Some(&render),
                    false,
                    crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                )
                .unwrap();
                assert!(!close);
                assert!(request.is_none());
                action = outcome;
            },
        )
        .drop_without_applying_deltas();
        assert!(matches!(action, ModalAction::CancelReset));
        app.apply_loop_anim_modal_action(&mut modal, action, &ctx);
        assert!(matches!(modal.phase, LoopAnimPhase::Editing(_)));
        app.apply_loop_anim_modal_action(&mut modal, ModalAction::AskReset, &ctx);
        app.apply_loop_anim_modal_action(&mut modal, ModalAction::Reset, &ctx);
        let LoopAnimPhase::Editing(edit) = &mut modal.phase else {
            unreachable!()
        };
        assert!(edit.doc.layers.is_empty());
        assert_eq!(edit.revision, 1);
        assert_eq!(edit.doc.period_s, limits::PERIOD.default);
        assert!(edit.history.undo(&mut edit.doc));
        assert_eq!(*edit.doc, doc);
    }
    #[test]
    fn c2_fresh_open_and_loading_failure_do_not_create_or_replace_drafts() {
        let render = render_state();
        for broken in [false, true] {
            let mut app = super::super::tests::app();
            let doc = prepare_file(&mut app);
            let data = crate::data_dir::get();
            let key = opening::source_key(&doc.source);
            if broken {
                store::save_draft(&data, &key, &doc).unwrap();
                if let CombineSourceRef::File { path } = &doc.source.source {
                    std::fs::write(path, b"broken image").unwrap();
                }
            }
            let mut owner = LoopAnimDraftProcessOwner::start(data.clone()).unwrap();
            app.loop_anim_draft_writer = Some(owner.client());
            app.wgpu_render_state = Some(render.clone());
            let ctx = egui::Context::default();
            ctx.begin_pass(Default::default());
            app.open_loop_anim(&ctx, Some(0), false);
            ctx.end_pass().drop_without_applying_deltas();
            let mut modal = app.loop_anim.take().unwrap();
            let deadline = Instant::now() + std::time::Duration::from_secs(30);
            while matches!(modal.0.phase, LoopAnimPhase::Reading { .. }) {
                app.poll_loop_anim_open(&mut modal.0, &ctx);
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            assert!(matches!(
                modal.0.phase,
                LoopAnimPhase::Loading(Loading::Source { .. })
            ));
            assert!(
                !app.local_ai_remote_barrier_snapshot().is_quiesced(),
                "Loading admission owns the lease synchronously"
            );
            assert!(modal.0.autosave.is_none());
            assert!(matches!(modal.0.ui.playback, Playback::Paused(0.)));
            app.loop_anim = Some(modal);
            if broken {
                while app.loop_anim.is_some() {
                    tick(&mut app, &ctx);
                    assert!(Instant::now() < deadline);
                    std::thread::yield_now();
                }
            } else {
                wait_phase(&mut app, &ctx, |p| matches!(p, LoopAnimPhase::Editing(_)));
                let LoopAnimPhase::Editing(edit) = &app.loop_anim.as_ref().unwrap().0.phase else {
                    unreachable!()
                };
                assert_eq!(edit.revision, 0);
                assert!(edit.doc.layers.is_empty());
                assert!(matches!(
                    app.loop_anim.as_ref().unwrap().0.ui.playback,
                    Playback::Playing { position: 0., .. }
                ));
                app.close_loop_anim(LoopAnimCloseReason::User);
            }
            owner.shutdown_and_join();
            assert!(app.local_ai_remote_barrier_snapshot().is_quiesced());
            if broken {
                assert_eq!(
                    store::read_draft(&data, &key, doc.source.clone()).unwrap(),
                    Some(doc)
                );
            } else {
                assert!(!data.join("loop_animation.db").exists());
            }
        }
    }

    #[test]
    fn c2_every_adopted_close_flushes_committed_stroke_and_reset_state() {
        use crate::egui037_stage4_gpu_tests::OffscreenGpu;
        let gpu = OffscreenGpu::new();
        let ctx = egui::Context::default();
        for reason in [
            LoopAnimCloseReason::User,
            LoopAnimCloseReason::AppExit,
            LoopAnimCloseReason::RemoteAcquired,
            LoopAnimCloseReason::LoadFailed,
        ] {
            for confirm in [false, true] {
                let mut app = super::super::tests::app();
                let data = crate::data_dir::get();
                let (mut owner, release) = LoopAnimDraftProcessOwner::paused(data.clone());
                app.loop_anim_draft_writer = Some(owner.client());
                let edit = super::super::lifecycle_tests::gpu_tests::edit(&gpu, &ctx);
                let source = edit.doc.source.clone();
                let key = opening::source_key(&source);
                let mut modal = session(LoopAnimPhase::Editing(edit));
                modal.autosave = Some(crate::loop_anim::autosave::LoopAnimAutosave::new(
                    key.clone(),
                    0,
                ));
                super::super::lifecycle_tests::gpu_tests::begin_stroke(&mut modal);
                if confirm {
                    app.apply_loop_anim_modal_action(&mut modal, ModalAction::AskReset, &ctx);
                    assert!(
                        matches!(&modal.phase,LoopAnimPhase::Editing(edit) if edit.stroke.is_some())
                    );
                    if let LoopAnimPhase::Editing(edit) = &mut modal.phase {
                        edit.finish_stroke(&mut modal.ui.mask);
                    }
                    app.apply_loop_anim_modal_action(&mut modal, ModalAction::AskReset, &ctx);
                }
                app.loop_anim = Some(LoopAnimSession(Box::new(modal)));
                app.close_loop_anim(reason);
                release.send(()).unwrap();
                owner.shutdown_and_join();
                let saved = store::read_draft(&data, &key, source).unwrap().unwrap();
                let local_adjust_core::LocalMask::RasterVector(mask) = &saved.layers[0].mask.source
                else {
                    unreachable!()
                };
                assert!(mask.alpha.iter().any(|v| *v > 0.));
                let deadline = Instant::now() + std::time::Duration::from_secs(10);
                while app.loop_anim_tail.is_some() {
                    app.poll_loop_anim_tail(&ctx);
                    assert!(Instant::now() < deadline);
                    std::thread::yield_now();
                }
            }
        }
    }
}
