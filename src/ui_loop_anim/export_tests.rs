use super::*;
use crate::depth_export::{DepthExportEvent, DepthExportJob, ExportFailure};
use crate::loop_anim::export::{LoopAnimExportOutcome, RecipeSave};
use crate::rename_key_migration::{STORES, StoreMutationEffects};
use std::sync::atomic::{AtomicBool, Ordering};

fn saved_effects() -> StoreMutationEffects {
    let mut effects = StoreMutationEffects::default();
    effects.record_rows_changed(
        STORES
            .iter()
            .find(|s| s.table == "loop_anim_recipes")
            .unwrap(),
        1,
    );
    effects
}
#[test]
fn c3_export_outcomes_share_exact_notices_and_only_saved_recipe_invalidates_index() {
    let mut app = super::tests::app();
    let path = app.tmp.path().join("out.gif");
    app.loop_anim_index_stale = false;
    let applied = app.apply_loop_anim_export_outcome(LoopAnimExportOutcome::Published {
        path: path.clone(),
        bytes: Some(17),
        recipe: RecipeSave::Saved {
            effects: saved_effects(),
        },
    });
    assert_eq!(applied.published, Some((path.clone(), Some(17))));
    assert!(applied.notice.is_empty());
    assert!(app.loop_anim_index_stale);
    app.loop_anim_index_stale = false;
    let applied = app.apply_loop_anim_export_outcome(LoopAnimExportOutcome::Published {
        path: path.clone(),
        bytes: Some(17),
        recipe: RecipeSave::Failed {
            reason: "disk full".into(),
        },
    });
    assert_eq!(
        applied.notice,
        "書き出しました。構成を保存できなかったため、このファイルからは開き直せません"
    );
    assert!(applied.published.is_some());
    assert!(!app.loop_anim_index_stale);
    let applied = app.apply_loop_anim_export_outcome(LoopAnimExportOutcome::Skipped { path });
    assert_eq!(
        applied.notice,
        "同じ名前のファイルがあるため、書き出しませんでした"
    );
    assert!(applied.published.is_none());
    assert!(!app.loop_anim_index_stale);
    let applied = app.apply_loop_anim_export_outcome(LoopAnimExportOutcome::Cancelled);
    assert!(applied.notice.is_empty() && applied.published.is_none());
    let applied = app.apply_loop_anim_export_outcome(LoopAnimExportOutcome::Failed(
        ExportFailure::Failed("encoder failed".into()),
    ));
    assert_eq!(applied.notice, "encoder failed");
    assert!(!app.loop_anim_index_stale);
}
#[test]
fn c3_runtime_export_defaults_fit_each_new_document_without_persisting_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let doc = crate::loop_anim::store::test_doc(&tmp.path().join("source.png"));
    let options = exporting::fit_options(&doc, LoopAnimExportOptions::default());
    assert_eq!(options.long_edge, 8);
    options.validate(&doc).unwrap();
    let gif = exporting::fit_options(
        &doc,
        LoopAnimExportOptions {
            format: ExportFormat::Gif,
            repeats: 9,
            ..options
        },
    );
    assert_eq!(gif.repeats, 1);
    assert_eq!(gif.canvas_size(&doc), [8, 8]);
    gif.validate(&doc).unwrap();
}

#[test]
fn c3_draft_camera_restores_its_authoring_aspect_before_runtime_export_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    let mut doc = crate::loop_anim::store::test_doc(&tmp.path().join("source.png"));
    doc.work_size = [640, 480];
    doc.basis.composed_size = doc.work_size;
    doc.camera = Some(CameraMotion::new(AspectRatio::Square));
    doc.validate().unwrap();
    let options = exporting::fit_options(&doc, LoopAnimExportOptions::default());
    assert_eq!(options.aspect, AspectRatio::Square);
    options.validate(&doc).unwrap();
}

#[test]
fn c3_first_export_defaults_repeat_current_period_while_recipe_and_runtime_choices_remain() {
    let tmp = tempfile::tempdir().unwrap();
    let mut doc = crate::loop_anim::store::test_doc(&tmp.path().join("source.png"));
    doc.period_s = 1.;
    let defaults = LoopAnimExportOptions::default();
    let first = exporting::dialog_options(
        &doc,
        AspectRatio::Source,
        &defaults,
        &LoopAnimOrigin::New,
        None,
    );
    assert_eq!(first.repeats, 3);
    assert_eq!(first.long_edge, 8);
    assert_eq!(first.fps, 30);
    let remembered = LoopAnimExportOptions {
        fps: 24,
        repeats: 2,
        ..first.clone()
    };
    let next = exporting::dialog_options(
        &doc,
        AspectRatio::Source,
        &remembered,
        &LoopAnimOrigin::New,
        Some(&remembered),
    );
    assert_eq!(next, remembered);
    let exported = LoopAnimExportOptions {
        repeats: 1,
        ..remembered
    };
    let path = tmp.path().join("out.mp4");
    let origin = LoopAnimOrigin::Reopen {
        output_key: crate::adjustment_db::normalize_path(&path),
        output_path: path,
        format: ExportFormat::Mp4,
    };
    assert_eq!(
        exporting::dialog_options(&doc, AspectRatio::Source, &exported, &origin, None),
        exported
    );
}

mod gpu_tests {
    use super::super::canvas_tests::gpu_tests::{editing, render_state};
    use super::*;
    fn session(edit: Editing) -> Session {
        Session {
            phase: LoopAnimPhase::Editing(edit),
            ui: super::super::tests::state(),
            underlay: [0; 3],
            uploaded_frame: None,
            autosave: None,
            origin: LoopAnimOrigin::New,
            export_options: Default::default(),
        }
    }
    fn ready(
        app: &crate::app::AppTestEnvForTest,
        render: &egui_wgpu::RenderState,
        ctx: &egui::Context,
    ) -> Editing {
        let mut doc = crate::loop_anim::store::test_doc(&app.tmp.path().join("source.png"));
        let mut mask = local_adjust_core::RasterVectorMask::empty(8, 8);
        mask.alpha_mut().fill(0.1234);
        doc.freeze = Some(AnimMask {
            source: local_adjust_core::LocalMask::RasterVector(mask),
            feather_px: 0.,
            ..Default::default()
        });
        let mut edit = editing(
            render,
            ctx,
            doc,
            egui::ColorImage::new([8, 8], vec![egui::Color32::WHITE; 64]),
        );
        edit.worker.request(0, edit.doc.clone()).unwrap();
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        while !edit.can_export() {
            ctx.begin_pass(Default::default());
            edit.poll(ctx, render, &mut None).unwrap();
            ctx.end_pass().drop_without_applying_deltas();
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        edit
    }

    #[test]
    fn c3_export_dialog_resolves_books_root_only_on_open_and_never_per_frame() {
        use crate::app::main_drop::take_books_root_resolutions_for_test;
        let mut app = super::super::tests::app();
        app.settings.book_root = Some(app.tmp.path().join("isolated-shelf"));
        let render = render_state();
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let edit = ready(&app, &render, &ctx);
        let mut s = session(edit);
        take_books_root_resolutions_for_test();
        for _ in 0..3 {
            ctx.begin_pass(Default::default());
            app.handle_loop_anim_export_dialog(&mut s, &ctx);
            ctx.end_pass().drop_without_applying_deltas();
            assert!(matches!(s.phase, LoopAnimPhase::Editing(_)));
            assert_eq!(take_books_root_resolutions_for_test(), 0);
        }
        ctx.begin_pass(Default::default());
        app.open_loop_anim_export_dialog(&mut s, &ctx);
        ctx.end_pass().drop_without_applying_deltas();
        assert!(matches!(s.phase, LoopAnimPhase::ExportDialog { .. }));
        assert_eq!(take_books_root_resolutions_for_test(), 2);
        for _ in 0..3 {
            ctx.begin_pass(Default::default());
            app.handle_loop_anim_export_dialog(&mut s, &ctx);
            ctx.end_pass().drop_without_applying_deltas();
            assert!(matches!(s.phase, LoopAnimPhase::ExportDialog { .. }));
            assert_eq!(take_books_root_resolutions_for_test(), 0);
        }
        // Keep the delayed-read regression in this existing GPU fixture.
        // Release the first AppTestEnv before acquiring the next isolated profile.
        drop(s);
        drop(app);
        let mut app = super::super::tests::app();
        let root = app.tmp.path().join("isolated-shelf-file");
        std::fs::write(&root, b"not a directory").unwrap();
        app.settings.book_root = Some(root);
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let edit = ready(&app, &render, &ctx);
        let mut s = session(edit);
        let (_tx, rx) = std::sync::mpsc::channel();
        app.book_op_pending = Some(crate::books::BookOpPending {
            rx,
            shelf_scope: None,
            intent: crate::books::BookOpIntent::Unrelated,
        });
        take_books_root_resolutions_for_test();
        ctx.begin_pass(Default::default());
        app.open_loop_anim_export_dialog(&mut s, &ctx);
        ctx.end_pass().drop_without_applying_deltas();
        assert!(matches!(s.phase, LoopAnimPhase::ExportDialog { .. }));
        assert_eq!(take_books_root_resolutions_for_test(), 1);
        assert_eq!(
            app.book_export_choices().names,
            Err("本の一覧を読み込んでいます")
        );
        app.book_op_pending = None;
        ctx.begin_pass(Default::default());
        app.handle_loop_anim_export_dialog(&mut s, &ctx);
        ctx.end_pass().drop_without_applying_deltas();
        assert!(matches!(
            app.book_op_pending.as_ref().unwrap().intent,
            crate::books::BookOpIntent::List { .. }
        ));
        assert_eq!(take_books_root_resolutions_for_test(), 1);
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        while app.book_op_pending.is_some() {
            app.poll_book_op_pending(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(app.book_list_read_failed());
        take_books_root_resolutions_for_test();
        for _ in 0..3 {
            ctx.begin_pass(Default::default());
            app.handle_loop_anim_export_dialog(&mut s, &ctx);
            ctx.end_pass().drop_without_applying_deltas();
            assert!(app.book_op_pending.is_none());
            assert_eq!(
                app.book_export_choices().names,
                Err("本の一覧を読み込めませんでした")
            );
            assert_eq!(take_books_root_resolutions_for_test(), 0);
        }
    }

    fn controlled(
        app: &App,
        edit: Editing,
    ) -> (
        Session,
        std::sync::mpsc::Sender<DepthExportEvent<LoopAnimExportOutcome>>,
        Arc<AtomicBool>,
    ) {
        let (job, tx, cancel) = DepthExportJob::controlled_typed_for_test();
        let options =
            LoopAnimExportOptions::for_document(&edit.doc, ExportFormat::Gif, AspectRatio::Source);
        let allocation_bytes =
            crate::loop_anim::export::allocation_bytes(options.canvas_size(&edit.doc));
        let mut s = session(edit);
        let LoopAnimPhase::Editing(edit) = std::mem::replace(
            &mut s.phase,
            LoopAnimPhase::Loading(Loading::Failed(String::new())),
        ) else {
            unreachable!()
        };
        s.phase = LoopAnimPhase::Exporting {
            frozen_phase: 0.375,
            edit,
            operation: exporting::Operation {
                job: job.into(),
                allocation_bytes,
                options,
                completed: 0,
                total: 60,
                stopping: false,
                started: Instant::now(),
                _lease: Arc::new(app.local_ai_activity_lease()),
            },
        };
        (s, tx, cancel)
    }
    #[test]
    fn c3_export_gate_requires_current_upload_idle_worker_and_no_pending_edit() {
        let app = super::super::tests::app();
        let render = render_state();
        let ctx = egui::Context::default();
        let mut edit = ready(&app, &render, &ctx);
        assert!(edit.can_export());
        edit.parameter_before = Some(edit.doc.clone());
        assert!(!edit.can_export());
        edit.parameter_before = None;
        let mut ui = super::super::tests::state();
        ui.selected_layer = None;
        ui.canvas_mode = CanvasMode::Range;
        let transform = CanvasTransform::fit(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(80., 80.)),
            [8, 8],
            1.,
            egui::Vec2::ZERO,
        );
        edit.stroke = mask::start(
            edit.doc.clone(),
            SlotId::Freeze,
            &mut ui.mask,
            &edit.source,
            &transform,
            [0.5, 0.5],
        );
        assert!(edit.stroke.is_some());
        assert!(!edit.can_export());
        edit.stroke = None;
        let (done, _cancel) = edit.worker.hold_for_test();
        assert!(!edit.can_export());
        done();
        edit.revision += 1;
        assert!(!edit.can_export(), "applied old revision is not exportable");
    }
    #[test]
    fn c3_exporting_root_close_table_keeps_tray_and_cancels_real_exits() {
        use crate::app::root_lifecycle::RootCloseIntent as I;
        let render = render_state();
        let ctx = egui::Context::default();
        for (intent, tray, retained) in [
            (I::WindowClose, true, true),
            (I::TrayHide, false, false),
            (I::TrayHide, true, true),
            (I::WindowClose, false, false),
            (I::ApplicationQuit, true, false),
        ] {
            let mut app = super::super::tests::app();
            app.settings.minimize_to_tray_on_close = tray;
            app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
            let edit = ready(&app, &render, &ctx);
            let (s, tx, cancel) = controlled(&app, edit);
            app.loop_anim = Some(LoopAnimSession(Box::new(s)));
            let before = app.loop_anim_vram_bytes();
            assert!(before > 0);
            assert!(!app.accept_loop_anim_root_close(&ctx, intent));
            assert_eq!(app.loop_anim.is_some(), retained);
            assert_eq!(cancel.load(Ordering::Relaxed), !retained);
            if retained {
                assert_eq!(app.loop_anim_vram_bytes(), before);
                let LoopAnimPhase::Exporting { operation, .. } =
                    &app.loop_anim.as_ref().unwrap().0.phase
                else {
                    unreachable!()
                };
                assert!(!operation.stopping);
                app.close_loop_anim(LoopAnimCloseReason::User);
            }
            assert!(cancel.load(Ordering::Relaxed));
            let _ = tx.send(DepthExportEvent::Cancelled);
        }
    }
    #[test]
    fn c3_remote_tail_keeps_export_allocation_and_lease_until_saved_outcome_is_applied() {
        let mut app = super::super::tests::app();
        let render = render_state();
        let ctx = egui::Context::default();
        let edit = ready(&app, &render, &ctx);
        let weak = Arc::downgrade(&edit.gpu);
        let base = edit.gpu.resident_bytes() + edit.preview.draw_bytes() + edit.stroke_vram_bytes();
        let (s, tx, cancel) = controlled(&app, edit);
        let LoopAnimPhase::Exporting { operation, .. } = &s.phase else {
            unreachable!()
        };
        let reserved = operation.allocation_bytes;
        app.loop_anim = Some(LoopAnimSession(Box::new(s)));
        assert_eq!(app.loop_anim_vram_bytes(), base + reserved);
        assert_eq!(
            app.vram_accounting_snapshot()
                .subsystem_texels(crate::vram_budget::VramSubsystem::LoopAnimation)
                as u64,
            (base + reserved).div_ceil(4)
        );
        assert!(!app.local_ai_remote_barrier_snapshot().is_quiesced());
        app.close_loop_anim(LoopAnimCloseReason::RemoteAcquired);
        assert!(cancel.load(Ordering::Relaxed));
        assert!(app.loop_anim.is_none() && app.loop_anim_tail.is_some());
        assert_eq!(app.loop_anim_vram_bytes(), base + reserved);
        app.loop_anim_index_stale = false;
        app.loop_anim_index.set_keys_for_test(Default::default());
        let generation = app.loop_anim_index.generation_for_test();
        tx.send(DepthExportEvent::Finished(Ok(
            LoopAnimExportOutcome::Published {
                path: app.tmp.path().join("out.gif"),
                bytes: Some(100),
                recipe: RecipeSave::Saved {
                    effects: saved_effects(),
                },
            },
        )))
        .unwrap();
        app.poll_loop_anim_tail(&ctx);
        assert!(!app.loop_anim_index_stale);
        assert_eq!(app.loop_anim_index.generation_for_test(), generation + 1);
        assert!(app.loop_anim_tail.is_none());
        assert_eq!(app.loop_anim_vram_bytes(), 0);
        assert_eq!(
            app.vram_accounting_snapshot()
                .subsystem_texels(crate::vram_budget::VramSubsystem::LoopAnimation),
            0
        );
        assert!(weak.upgrade().is_none());
        assert!(app.local_ai_remote_barrier_snapshot().is_quiesced());
    }

    #[test]
    fn c3_export_session_and_tail_block_source_changes_until_terminal_effects_are_consumed() {
        let render = render_state();
        for tail in [false, true] {
            let mut app = super::super::tests::app();
            // Retire unrelated startup writers; exercise only the export owner.
            app.edit_preview_cache = None;
            app.book_resume_writer = None;
            app.rename_migration_journal_admission =
                crate::app::RenameMigrationJournalAdmission::Durable;
            let ctx = egui::Context::default();
            let edit = ready(&app, &render, &ctx);
            assert!(!app.rename_migration_writers_busy());
            let (s, tx, _) = controlled(&app, edit);
            app.loop_anim = Some(LoopAnimSession(Box::new(s)));
            if tail {
                app.close_loop_anim(LoopAnimCloseReason::RemoteAcquired);
                assert!(app.loop_anim_tail.is_some());
            }
            let refuse = |app: &mut App| {
                assert!(app.loop_anim_writes_pending());
                assert!(app.rename_migration_writers_busy());
                assert!(!app.admit_rename_migration_source_change(&ctx));
                assert_eq!(
                    app.fs_feedback_toast.as_ref().unwrap().0,
                    "ループアニメーションの保存が終わるまでお待ちください"
                );
            };
            refuse(&mut app);
            tx.send(DepthExportEvent::Finished(Ok(
                LoopAnimExportOutcome::Published {
                    path: app.tmp.path().join("out.gif"),
                    bytes: Some(100),
                    recipe: RecipeSave::Saved {
                        effects: saved_effects(),
                    },
                },
            )))
            .unwrap();
            // A finished worker still owns a write until App harvests its effects.
            refuse(&mut app);
            if tail {
                app.poll_loop_anim_tail(&ctx);
                assert!(app.loop_anim_tail.is_none());
            } else {
                let mut s = app.loop_anim.take().unwrap();
                app.poll_loop_anim_export(&mut s.0);
                app.loop_anim = Some(s);
                assert!(app.loop_anim_index_stale);
            }
            assert!(!app.loop_anim_writes_pending());
            assert!(!app.rename_migration_writers_busy());
            assert!(app.admit_rename_migration_source_change(&ctx));
        }
    }

    #[test]
    fn c3_saved_export_terminal_starts_index_reload_in_same_frame_for_session_and_tail() {
        let render = render_state();
        for tail in [false, true] {
            let mut app = super::super::tests::app();
            app.wgpu_render_state = Some(render.clone());
            let ctx = egui::Context::default();
            let edit = ready(&app, &render, &ctx);
            let recipe = crate::loop_anim::store::test_recipe((*edit.doc).clone());
            let (s, tx, _) = controlled(&app, edit);
            app.loop_anim = Some(LoopAnimSession(Box::new(s)));
            if tail {
                app.close_loop_anim(LoopAnimCloseReason::RemoteAcquired);
            }
            app.loop_anim_index.set_keys_for_test(Default::default());
            app.loop_anim_index_stale = false;
            let generation = app.loop_anim_index.generation_for_test();
            let output = app.tmp.path().join("out.gif");
            let key = crate::adjustment_db::normalize_path(&output);
            assert!(!app.loop_anim_index.contains_or_unloaded(&key));
            crate::loop_anim::store::save_recipe(&crate::data_dir::get(), &output, &recipe)
                .unwrap();
            tx.send(DepthExportEvent::Finished(Ok(
                LoopAnimExportOutcome::Published {
                    path: output,
                    bytes: Some(100),
                    recipe: RecipeSave::Saved {
                        effects: saved_effects(),
                    },
                },
            )))
            .unwrap();
            ctx.begin_pass(Default::default());
            if tail {
                app.poll_loop_anim_tail(&ctx);
                assert!(app.loop_anim_tail.is_none());
            } else {
                app.draw_loop_anim(&ctx);
                assert!(matches!(
                    app.loop_anim.as_ref().unwrap().0.phase,
                    LoopAnimPhase::ExportDone { .. }
                ));
            }
            // Starting the reload is synchronous UI state; worker timing cannot
            // make a later-frame reload satisfy this assertion.
            assert_eq!(app.loop_anim_index.generation_for_test(), generation + 1);
            assert!(!app.loop_anim_index_stale);
            ctx.end_pass().drop_without_applying_deltas();
            let deadline = Instant::now() + std::time::Duration::from_secs(5);
            while !app.loop_anim_index.contains_or_unloaded(&key) {
                app.poll_loop_anim_index(&ctx);
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
        }
    }

    #[test]
    fn loop_anim_panel_scrollbar_gutter_and_header_close_at_100_and_200_percent() {
        use crate::test_ui::scroll_layout::{HeightExpectation, ScrollGutter, ScrollLayout};
        use egui_kittest::kittest::Queryable;
        let app = super::super::tests::app();
        let render = render_state();
        for scale in [1.0, 2.0] {
            for phase in ["editing", "empty", "reset", "done"] {
                if phase == "empty" && scale != 1.0 {
                    continue;
                }
                let ctx = egui::Context::default();
                let mut edit = ready(&app, &render, &ctx);
                if phase == "editing" {
                    // The empty document fits at 100%. Exercise a genuinely
                    // scrolling panel at both scales; this fixture does not render GPU previews.
                    Arc::make_mut(&mut edit.doc).layers = super::super::tests::document().layers;
                }
                let mut s = session(edit);
                let LoopAnimPhase::Editing(edit) = s.phase else {
                    unreachable!()
                };
                s.phase = match phase {
                    "reset" => LoopAnimPhase::ConfirmReset(edit),
                    "done" => LoopAnimPhase::ExportDone {
                        edit,
                        frozen_phase: 0.375,
                        summary: exporting::Summary {
                            path: app.tmp.path().join("out.gif"),
                            size: [8, 8],
                            bytes: Some(100),
                            notice: String::new(),
                            warnings: (0..40)
                                .map(|i| format!("warning {i}: a wrapping export notice"))
                                .collect(),
                        },
                    },
                    _ => LoopAnimPhase::Editing(edit),
                };
                let mut harness = crate::test_ui::builder()
                    .with_size(egui::vec2(1093.0 / scale, 614.0 / scale))
                    .with_pixels_per_point(scale)
                    .with_context_setup(|ctx| {
                        crate::ui_fonts::configure_fonts(ctx);
                        crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                    })
                    .build_ui_state(
                        |ui, data: &mut (Session, bool, Option<ModalAction>)| {
                            let (close, _, action) = draw_session_with_input(
                                ui.ctx(),
                                &mut data.0,
                                Instant::now(),
                                &crate::keymap::Keymap::default(),
                                None,
                                false,
                                crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                            )
                            .unwrap();
                            data.1 |= close;
                            if !matches!(action, ModalAction::None) {
                                data.2 = Some(action);
                            }
                        },
                        (s, false, None),
                    );
                harness.run_steps(5);
                let close = harness.get_by_label("×").rect();
                let layout = ModalLayout::new(
                    harness.ctx.content_rect(),
                    harness.ctx.global_style().spacing.interact_size.y.max(
                        egui::TextStyle::Heading
                            .resolve(harness.ctx.global_style().as_ref())
                            .size,
                    ),
                    harness.ctx.global_style().spacing.item_spacing.y,
                );
                // Header height is font-dependent; compare its horizontal bounds here.
                if phase == "reset" || phase == "draft" {
                    let dialog = harness
                        .ctx
                        .data(|d| {
                            d.get_temp::<egui::Rect>(egui::Id::unique("loop_confirmation_rect"))
                        })
                        .unwrap();
                    assert!(dialog.contains_rect(close));
                } else {
                    assert!((close.right() - layout.header.right()).abs() <= 1.0 / scale);
                }
                assert!(harness.ctx.content_rect().contains_rect(close));
                if phase == "editing" || phase == "empty" || phase == "done" {
                    let (scroll, bounds, gutter) = harness
                        .ctx
                        .data(|data| {
                            data.get_temp::<(ScrollLayout, egui::Rect, ScrollGutter)>(
                                egui::Id::unique("loop_anim_panel_scroll_layout"),
                            )
                        })
                        .unwrap();
                    if phase == "empty" {
                        scroll.assert_height(HeightExpectation::Fits, bounds, scale);
                        assert!(
                            gutter.bar.is_none(),
                            "fitting panel must not show a scrollbar"
                        );
                    } else {
                        scroll.assert_height(HeightExpectation::Scrolls, bounds, scale);
                        gutter.assert_no_overlap(scale);
                    }
                }
                harness.get_by_label("×").click();
                harness.run_steps(3);
                let (_, closed, action) = harness.state();
                match phase {
                    "editing" | "empty" => assert!(*closed && action.is_none()),
                    "reset" => assert!(!closed && matches!(action, Some(ModalAction::CancelReset))),
                    "done" => {
                        assert!(!closed && matches!(action, Some(ModalAction::CloseExportDone)))
                    }
                    _ => unreachable!(),
                }
            }
        }
    }

    #[test]
    fn c3_export_dialog_preserves_playback_and_freezes_canvas_until_cancel() {
        let mut app = super::super::tests::app();
        let render = render_state();
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        for playing in [false, true] {
            let edit = ready(&app, &render, &ctx);
            let period = edit.doc.period_s;
            let mut s = session(edit);
            let started = Instant::now();
            s.ui.playback = if playing {
                Playback::Playing {
                    started,
                    position: 0.375,
                }
            } else {
                Playback::Paused(0.375)
            };
            app.open_loop_anim_export_dialog(&mut s, &ctx);
            let LoopAnimPhase::ExportDialog { frozen_phase, .. } = &s.phase else {
                panic!()
            };
            let frozen = *frozen_phase;
            assert!((0.0..1.0).contains(&frozen));
            if !playing {
                assert_eq!(frozen, 0.375);
            }
            for seconds in [0.0, period * 0.5, period * 2.75] {
                ctx.run_ui(Default::default(), |ui| {
                    draw_session_with_input(
                        ui.ctx(),
                        &mut s,
                        started + std::time::Duration::from_secs_f32(seconds),
                        &crate::keymap::Keymap::default(),
                        None,
                        false,
                        crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                    )
                    .unwrap();
                })
                .drop_without_applying_deltas();
                assert_eq!(
                    ctx.data(|data| data
                        .get_temp::<f32>(egui::Id::unique("loop_anim_frozen_canvas_phase"))),
                    Some(frozen)
                );
            }
            app.apply_loop_anim_export_dialog_action(
                &mut s,
                &ctx,
                export_dialog::Action::Cancel,
                |_| panic!(),
            );
            assert!(matches!(s.phase, LoopAnimPhase::Editing(_)));
            assert_playback(&s, playing, started);
        }
    }

    fn assert_playback(s: &Session, playing: bool, started: Instant) {
        if playing {
            assert!(
                matches!(s.ui.playback, Playback::Playing { started: actual, position }
                if actual == started && position == 0.375)
            );
        } else {
            assert!(matches!(s.ui.playback, Playback::Paused(0.375)));
        }
    }

    #[test]
    fn c3_export_terminal_and_done_close_preserve_playback_and_frozen_phase() {
        let mut app = super::super::tests::app();
        let render = render_state();
        let ctx = egui::Context::default();
        for playing in [false, true] {
            for terminal in ["cancelled", "failed", "published"] {
                let edit = ready(&app, &render, &ctx);
                let (mut s, tx, _) = controlled(&app, edit);
                let started = Instant::now();
                s.ui.playback = if playing {
                    Playback::Playing {
                        started,
                        position: 0.375,
                    }
                } else {
                    Playback::Paused(0.375)
                };
                let outcome = match terminal {
                    "cancelled" => LoopAnimExportOutcome::Cancelled,
                    "failed" => LoopAnimExportOutcome::Failed(ExportFailure::Failed(
                        "controlled export failure".into(),
                    )),
                    _ => LoopAnimExportOutcome::Published {
                        path: app.tmp.path().join("out.gif"),
                        bytes: Some(100),
                        recipe: RecipeSave::Saved {
                            effects: saved_effects(),
                        },
                    },
                };
                if terminal == "cancelled" {
                    let LoopAnimPhase::Exporting { operation, .. } = &mut s.phase else {
                        panic!()
                    };
                    operation.cancel();
                    assert_playback(&s, playing, started);
                }
                tx.send(DepthExportEvent::Finished(Ok(outcome))).unwrap();
                app.poll_loop_anim_export(&mut s);
                assert_playback(&s, playing, started);
                if terminal == "published" {
                    let LoopAnimPhase::ExportDone { frozen_phase, .. } = &s.phase else {
                        panic!()
                    };
                    assert_eq!(*frozen_phase, 0.375);
                    app.apply_loop_anim_modal_action(&mut s, ModalAction::CloseExportDone, &ctx);
                    assert_playback(&s, playing, started);
                }
                assert!(matches!(s.phase, LoopAnimPhase::Editing(_)));
            }
        }
    }

    #[test]
    fn c3_export_dialog_folder_cancel_and_done_close_request_root_repaint_after_mutation() {
        let mut app = super::super::tests::app();
        let render = render_state();
        let ctx = egui::Context::default();
        let edit = ready(&app, &render, &ctx);
        let period = edit.doc.period_s;
        let mut s = session(edit);
        s.ui.playback = Playback::Playing {
            started: Instant::now(),
            position: 0.375,
        };
        s.ui.playback.toggle(Instant::now(), period);
        let Playback::Paused(position) = s.ui.playback else {
            panic!("playback must be stopped before opening export settings")
        };
        app.open_loop_anim_export_dialog(&mut s, &ctx);
        assert!(matches!(s.ui.playback, Playback::Paused(p) if p == position));
        let (repaint, requests) = std::sync::mpsc::channel();
        ctx.set_repaint_observer(move |request| {
            let _ = repaint.send((request.viewport_id, request.delay));
        });
        for chosen in [Some(app.tmp.path().join("chosen")), None] {
            let expected = match &s.phase {
                LoopAnimPhase::ExportDialog { dialog, .. } => {
                    chosen.clone().unwrap_or(dialog.directory())
                }
                _ => unreachable!(),
            };
            app.apply_loop_anim_export_dialog_action(
                &mut s,
                &ctx,
                export_dialog::Action::ChooseFolder,
                |_| chosen,
            );
            assert_eq!(
                requests.try_recv().unwrap(),
                (egui::ViewportId::ROOT, std::time::Duration::ZERO)
            );
            let LoopAnimPhase::ExportDialog { dialog, .. } = &s.phase else {
                unreachable!()
            };
            assert_eq!(dialog.directory(), expected);
        }
        app.apply_loop_anim_export_dialog_action(
            &mut s,
            &ctx,
            export_dialog::Action::Cancel,
            |_| panic!("Cancel must not open a picker"),
        );
        assert!(matches!(s.phase, LoopAnimPhase::Editing(_)));
        assert!(matches!(s.ui.playback, Playback::Paused(p) if p == position));
        assert_eq!(
            requests.try_recv().unwrap(),
            (egui::ViewportId::ROOT, std::time::Duration::ZERO)
        );
        let LoopAnimPhase::Editing(edit) = s.phase else {
            unreachable!()
        };
        s.phase = LoopAnimPhase::ExportDone {
            frozen_phase: 0.375,
            edit,
            summary: exporting::Summary {
                path: app.tmp.path().join("out.gif"),
                size: [8, 8],
                bytes: None,
                warnings: vec![],
                notice: String::new(),
            },
        };
        app.apply_loop_anim_modal_action(&mut s, ModalAction::CloseExportDone, &ctx);
        assert!(matches!(s.phase, LoopAnimPhase::Editing(_)));
        assert!(matches!(s.ui.playback, Playback::Paused(p) if p == position));
        assert_eq!(
            requests.try_recv().unwrap(),
            (egui::ViewportId::ROOT, std::time::Duration::ZERO)
        );
        assert!(requests.try_recv().is_err());
    }
    #[test]
    fn c3_actual_child_escape_cancels_export_and_closes_done_before_canvas_binding() {
        let mut app = super::super::tests::app();
        let render = render_state();
        let ctx = egui::Context::default();
        let edit = ready(&app, &render, &ctx);
        let (mut s, _tx, cancel) = controlled(&app, edit);
        let keymap = crate::keymap::Keymap::from_ini_str("[LocalAdjust]\nLaToolBrush = Esc\n");
        assert!(fixed_key_overridden(&keymap, crate::keymap::KeyName::Esc));
        let input = || egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        #[cfg(windows)]
        crate::key_input::arm_test_synthetic_input(0xE1094, egui::ViewportId::ROOT);
        ctx.run_ui(input(), |ui| {
            let (close, request, _) = draw_session_with_input(
                ui.ctx(),
                &mut s,
                Instant::now(),
                &keymap,
                Some(&render),
                false,
                crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
            )
            .unwrap();
            assert!(!close && request.is_none());
        })
        .drop_without_applying_deltas();
        assert!(cancel.load(Ordering::Relaxed));
        let LoopAnimPhase::Exporting { edit, .. } = std::mem::replace(
            &mut s.phase,
            LoopAnimPhase::Loading(Loading::Failed(String::new())),
        ) else {
            unreachable!()
        };
        s.phase = LoopAnimPhase::ExportDone {
            frozen_phase: 0.375,
            edit,
            summary: exporting::Summary {
                path: app.tmp.path().join("out.gif"),
                size: [8, 8],
                bytes: None,
                warnings: vec![],
                notice: String::new(),
            },
        };
        ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |_| {},
        )
        .drop_without_applying_deltas();
        #[cfg(windows)]
        crate::key_input::arm_test_synthetic_input(0xE1094, egui::ViewportId::ROOT);
        let mut action = ModalAction::None;
        ctx.run_ui(input(), |ui| {
            let (close, request, result) = draw_session_with_input(
                ui.ctx(),
                &mut s,
                Instant::now(),
                &keymap,
                Some(&render),
                false,
                crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
            )
            .unwrap();
            assert!(!close && request.is_none());
            action = result;
        })
        .drop_without_applying_deltas();
        assert!(matches!(action, ModalAction::CloseExportDone));
        app.apply_loop_anim_modal_action(&mut s, action, &ctx);
        assert!(matches!(s.phase, LoopAnimPhase::Editing(_)));
    }
    #[test]
    fn c3_actual_app_export_uses_frozen_resources_and_returns_to_editing_after_done() {
        actual_app_export_roundtrip(false);
    }

    #[test]
    fn stage_d_actual_app_export_and_recipe_reopen_preserve_all_color_light_and_particle_layers() {
        actual_app_export_roundtrip(true);
    }

    fn actual_app_export_roundtrip(stage_d: bool) {
        let mut app = super::super::tests::app();
        let render = render_state();
        let ctx = egui::Context::default();
        let mut owner = crate::depth_export::DepthExportProcessOwner::default();
        app.depth_export_workers = Some(owner.client());
        app.wgpu_render_state = Some(render.clone());
        image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 255, 255, 255]))
            .save(app.tmp.path().join("source.png"))
            .unwrap();
        let mut edit = ready(&app, &render, &ctx);
        if stage_d {
            let mut next = (*edit.doc).clone();
            next.layers = [
                EffectKind::Flicker,
                EffectKind::Sparkle,
                EffectKind::LightSweep,
                EffectKind::HueCycle,
                EffectKind::Particles,
            ]
            .into_iter()
            .enumerate()
            .map(|(index, kind)| LoopAnimLayer {
                id: index as u32 + 1,
                name: kind.label().into(),
                enabled: true,
                mask: AnimMask::default(),
                effect: kind.effect(),
            })
            .collect();
            edit.adopt(next, false).unwrap();
            let deadline = Instant::now() + std::time::Duration::from_secs(10);
            while !edit.can_export() {
                ctx.begin_pass(Default::default());
                edit.poll(&ctx, &render, &mut None).unwrap();
                ctx.end_pass().drop_without_applying_deltas();
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
        }
        let options =
            LoopAnimExportOptions::for_document(&edit.doc, ExportFormat::Gif, AspectRatio::Source);
        let expected = edit.doc.clone();
        let mut s = session(edit);
        s.export_options = options.clone();
        let started = Instant::now();
        s.ui.playback = Playback::Playing {
            started,
            position: 0.375,
        };
        app.open_loop_anim_export_dialog(&mut s, &ctx);
        let LoopAnimPhase::ExportDialog { frozen_phase, .. } = &s.phase else {
            panic!()
        };
        let frozen = *frozen_phase;
        assert_playback(&s, true, started);
        let folder = app.tmp.path().join("exports");
        let submission = export_dialog::Submission {
            options: options.clone(),
            output: crate::loop_anim::export::LoopAnimOutput::New {
                naming: crate::anim_export_ui::Naming {
                    destination: crate::anim_export_ui::Destination::Folder {
                        path: folder.clone(),
                    },
                    template: "out".into(),
                    overwrite: crate::export_batch::OverwritePolicy::Rename,
                },
            },
            source: crate::anim_export_ui::SourceNaming::from_path(
                app.tmp.path().join("source.png"),
            ),
        };
        let shelf_owner = |app: &App| {
            app.book_op_pending.as_ref().map(|pending| {
                (
                    std::mem::discriminant(&pending.intent),
                    pending.shelf_scope.as_ref().map(|scope| scope.root.clone()),
                )
            })
        };
        let before_owner = shelf_owner(&app);
        app.start_loop_anim_export(&mut s, &ctx, submission);
        assert_eq!(
            shelf_owner(&app),
            before_owner,
            "ordinary export cannot replace the shelf list owner"
        );
        assert!(
            matches!(s.phase, LoopAnimPhase::Exporting { frozen_phase, .. } if frozen_phase == frozen)
        );
        assert_playback(&s, true, started);
        assert!(app.loop_anim_last_export_options.is_some());
        let deadline = Instant::now() + std::time::Duration::from_secs(30);
        while matches!(s.phase, LoopAnimPhase::Exporting { .. }) {
            app.poll_loop_anim_export(&mut s);
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        let LoopAnimPhase::ExportDone {
            summary,
            frozen_phase,
            ..
        } = &s.phase
        else {
            panic!("expected published completion")
        };
        assert_eq!(*frozen_phase, frozen);
        assert_playback(&s, true, started);
        assert_eq!(summary.path, folder.join("out.gif"));
        assert_eq!(summary.size, [8, 8]);
        let recipe = crate::loop_anim::store::read_recipe(&crate::data_dir::get(), &summary.path)
            .unwrap()
            .unwrap();
        assert_eq!(recipe.export, options);
        assert_eq!(
            recipe.doc.to_draft_json().unwrap(),
            expected.to_draft_json().unwrap()
        );
        let reopened = opening::read_reopen(
            &crate::data_dir::get(),
            summary.path.clone(),
            &AtomicBool::new(false),
        )
        .unwrap();
        let reopened = reopened.candidate.unwrap().unwrap();
        assert_eq!(
            reopened.to_draft_json().unwrap(),
            expected.to_draft_json().unwrap()
        );
        let local_adjust_core::LocalMask::RasterVector(original) =
            &expected.freeze.as_ref().unwrap().source
        else {
            unreachable!()
        };
        let local_adjust_core::LocalMask::RasterVector(restored) =
            &reopened.freeze.as_ref().unwrap().source
        else {
            unreachable!()
        };
        assert!(
            original
                .alpha
                .iter()
                .zip(restored.alpha.iter())
                .all(|(a, b)| (a - b).abs() <= 1. / 255.)
        );
        app.apply_loop_anim_modal_action(&mut s, ModalAction::CloseExportDone, &ctx);
        assert!(matches!(s.phase, LoopAnimPhase::Editing(_)));
        owner.shutdown_and_join();
        assert_playback(&s, true, started);
    }
}
