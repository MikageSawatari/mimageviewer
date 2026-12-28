use super::*;
use crate::loop_anim::store;
use std::sync::atomic::AtomicBool;

fn fixture(app: &mut crate::app::AppTestEnvForTest) -> (std::path::PathBuf, LoopAnimRecipe) {
    let source = app.tmp.path().join("material.png");
    std::fs::write(&source, b"metadata check only").unwrap();
    let mut recipe = store::test_recipe(store::test_doc(&source));
    recipe.doc.period_s = 4.;
    recipe.export.repeats = 2;
    let output = app.tmp.path().join("output.mp4");
    store::save_recipe(&crate::data_dir::get(), &output, &recipe).unwrap();
    (output, recipe)
}

fn assert_migration_admission(reopen: bool) {
    use crate::loop_anim::draft_writer::LoopAnimDraftProcessOwner;
    use crate::rename_key_migration::PathMigrationJob;
    for stage in ["renaming", "queued", "running", "boot_retry"] {
        let mut app = super::tests::app();
        let doc = super::c2_tests::prepare_file(&mut app);
        let data = crate::data_dir::get();
        let source = crate::image_combine::store::source_path(&doc.source.source).to_owned();
        let old = app.tmp.path().join("before-rename.png");
        let mut draft = store::test_doc(&old);
        draft.period_s = 4.;
        let old_key = opening::source_key(&draft.source);
        store::save_draft(&data, &old_key, &draft).unwrap();
        let output = app.tmp.path().join("output.mp4");
        let recipe = store::test_recipe(doc.clone());
        store::save_recipe(&data, &output, &recipe).unwrap();
        if reopen {
            app.items = vec![GridItem::Video(output)];
        }
        let mut owner = LoopAnimDraftProcessOwner::start(data.clone()).unwrap();
        app.loop_anim_draft_writer = Some(owner.client());
        let job = PathMigrationJob::shell_rename(old.clone(), source.clone(), false);
        let (_tx, rx) = std::sync::mpsc::channel();
        let (_rename_tx, rename_rx) = std::sync::mpsc::channel();
        match stage {
            "renaming" => {
                app.rename_pending = Some(crate::ui_dialogs::rename_item::RenamePending {
                    source_path: old.clone(),
                    destination_path: source.clone(),
                    rx: rename_rx.into(),
                    collection_scope:
                        crate::collection_store::CollectionSourceMigrationScope::Exact,
                });
            }
            "queued" => app.rename_migration_queue.push_back(job),
            "running" => {
                app.rename_migration_in_flight =
                    Some(crate::app::RenameMigrationInFlight::Generic { job, rx });
            }
            "boot_retry" => app.rename_migration_boot_retry.push(job),
            _ => unreachable!(),
        }
        let ctx = egui::Context::default();
        ctx.begin_pass(Default::default());
        let reason = if reopen {
            app.loop_anim_reopen_disabled_reason(Some(0), false)
        } else {
            app.loop_anim_disabled_reason(Some(0), false)
        };
        let expected = if stage == "renaming" {
            "名前の変更が完了するまでお待ちください"
        } else {
            "名前変更後の情報を移行しています"
        };
        assert_eq!(reason.as_deref(), Some(expected), "{stage}");
        let open = |app: &mut App| {
            if reopen {
                app.open_loop_anim_reopen(&ctx, Some(0), false);
            } else {
                app.open_loop_anim(&ctx, Some(0), false);
            }
        };
        open(&mut app);
        assert!(app.loop_anim.is_none(), "{stage}");
        assert!(!app.loop_anim_draft_writer.as_ref().unwrap().is_busy());
        assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, expected);
        assert!(
            store::read_draft(&data, &opening::source_key(&doc.source), doc.source.clone())
                .unwrap()
                .is_none()
        );

        // Complete the actual key rewrite before allowing a new Read.
        let report = crate::rename_key_migration::run_at(&data, &old, &source);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        app.rename_pending = None;
        app.rename_migration_queue.clear();
        app.rename_migration_in_flight = None;
        app.rename_migration_boot_retry.clear();
        open(&mut app);
        let mut session = app
            .loop_anim
            .take()
            .expect("opens after migration completes");
        let LoopAnimPhase::Reading { job, .. } = &mut session.0.phase else {
            panic!("expected Reading");
        };
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        let read = loop {
            if let Some(result) = job.poll(&app).unwrap() {
                break result;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        };
        let candidate = read.candidate.unwrap().expect("saved composition survives");
        assert_eq!(
            candidate.period_s,
            if reopen {
                recipe.doc.period_s
            } else {
                draft.period_s
            }
        );
        assert_eq!(candidate.source, doc.source);
        app.loop_anim = Some(session);
        app.close_loop_anim(LoopAnimCloseReason::User);
        ctx.end_pass().drop_without_applying_deltas();
        owner.shutdown_and_join();
        assert_eq!(
            store::read_draft(&data, &opening::source_key(&doc.source), doc.source.clone())
                .unwrap()
                .unwrap()
                .period_s,
            draft.period_s
        );
    }
}

#[test]
fn c3_new_open_refuses_pending_key_migration_and_reads_migrated_draft_after_completion() {
    assert_migration_admission(false);
}

#[test]
fn c3_reopen_refuses_pending_key_migration_and_opens_after_completion() {
    assert_migration_admission(true);
}

#[test]
fn c3_reopen_reads_only_checked_recipe_and_preserves_existing_draft() {
    let mut app = super::tests::app();
    let (output, recipe) = fixture(&mut app);
    let data = crate::data_dir::get();
    let key = opening::source_key(&recipe.doc.source);
    let conn = rusqlite::Connection::open(data.join("loop_animation.db")).unwrap();
    conn.execute("INSERT INTO loop_anim_drafts VALUES (?1, '{}', 0)", [&key])
        .unwrap();
    let result = opening::read_reopen(&data, output.clone(), &AtomicBool::new(false)).unwrap();
    assert_eq!(result.candidate.unwrap().unwrap(), recipe.doc);
    assert_eq!(result.export_options, Some(recipe.export.clone()));
    assert_eq!(result.request.source, recipe.doc.source);
    assert_eq!(result.request.long_edge, 8);
    let json: String = conn
        .query_row(
            "SELECT doc FROM loop_anim_drafts WHERE source_key=?1",
            [&key],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(json, "{}");
}

#[test]
fn c3_reopen_missing_invalid_and_missing_source_never_replace_draft() {
    let mut app = super::tests::app();
    let (output, recipe) = fixture(&mut app);
    let data = crate::data_dir::get();
    let key = opening::source_key(&recipe.doc.source);
    store::save_draft(&data, &key, &recipe.doc).unwrap();
    let token = AtomicBool::new(false);
    assert!(
        opening::read_reopen(&data, app.tmp.path().join("absent.gif"), &token)
            .err()
            .unwrap()
            .contains("構成がありません")
    );
    std::fs::remove_file(crate::image_combine::store::source_path(
        &recipe.doc.source.source,
    ))
    .unwrap();
    assert_eq!(
        opening::read_reopen(&data, output.clone(), &token)
            .err()
            .unwrap(),
        "元の画像が見つかりません"
    );
    let conn = rusqlite::Connection::open(data.join("loop_animation.db")).unwrap();
    conn.execute("UPDATE loop_anim_recipes SET recipe='{}'", [])
        .unwrap();
    assert!(opening::read_reopen(&data, output, &token).is_err());
    assert_eq!(
        store::read_draft(&data, &key, recipe.doc.source.clone()).unwrap(),
        Some(recipe.doc)
    );
    assert_eq!(
        conn.query_row("SELECT count(*) FROM loop_anim_recipes", [], |r| r
            .get::<_, u32>(0))
            .unwrap(),
        1
    );
}

#[test]
fn c3_reopen_reading_never_queues_a_draft_read_and_resolves_mounted_source() {
    let mut app = super::tests::app();
    let (output, recipe) = fixture(&mut app);
    let CombineSourceRef::File { path } = &recipe.doc.source.source else {
        unreachable!()
    };
    app.items = vec![
        GridItem::Video(output.clone()),
        GridItem::Image(path.clone()),
    ];
    app.visible_indices = vec![0, 1];
    let (mut owner, release) =
        crate::loop_anim::draft_writer::LoopAnimDraftProcessOwner::paused(crate::data_dir::get());
    let writer = owner.client();
    app.loop_anim_draft_writer = Some(writer.clone());
    let ctx = egui::Context::default();
    ctx.begin_pass(Default::default());
    app.open_loop_anim_reopen(&ctx, Some(0), false);
    let mut session = app
        .loop_anim
        .take()
        .expect("reopen must read without waiting for the draft writer");
    let LoopAnimPhase::Reading { request, job } = &mut session.0.phase else {
        panic!("reading required")
    };
    assert!(matches!(request, opening::ReadRequest::Reopen(path) if *path == output));
    assert!(app.local_ai_remote_barrier_snapshot().is_quiesced());
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    let result = loop {
        if let Some(result) = job.poll(&app).unwrap() {
            break result;
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    };
    assert_eq!(result.request.index, Some(1));
    assert!(
        !writer.is_busy(),
        "reopening an output must not enqueue a draft read"
    );
    assert_eq!(result.export_options, Some(recipe.export));
    assert!(session.0.autosave.is_none());
    app.loop_anim = Some(session);
    app.close_loop_anim(LoopAnimCloseReason::User);
    release.send(()).unwrap();
    owner.shutdown_and_join();
    assert!(
        store::read_draft(
            &crate::data_dir::get(),
            &opening::source_key(&recipe.doc.source),
            recipe.doc.source
        )
        .unwrap()
        .is_none()
    );
    ctx.end_pass().drop_without_applying_deltas();
}

#[test]
fn c3_reopen_menu_requires_single_effective_mp4_or_gif_and_loaded_index_membership() {
    let mut app = super::tests::app();
    let mp4 = app.tmp.path().join("output.MP4");
    let gif = app.tmp.path().join("output.GIF");
    app.items = vec![
        GridItem::Video(mp4.clone()),
        GridItem::Image(gif.clone()),
        GridItem::Image(app.tmp.path().join("plain.png")),
    ];
    app.visible_indices = vec![0, 1, 2];
    assert!(app.loop_anim_reopen_visible(Some(0), false));
    assert!(app.loop_anim_reopen_visible(Some(1), false));
    assert!(!app.loop_anim_reopen_visible(Some(2), false));
    app.checked.insert(1);
    assert!(
        app.loop_anim_reopen_visible(Some(2), false),
        "checked output owns the action"
    );
    app.checked.insert(0);
    assert!(!app.loop_anim_reopen_visible(Some(1), false));
    app.checked.clear();
    app.loop_anim_index
        .set_keys_for_test(std::collections::HashSet::from([
            crate::adjustment_db::normalize_path(&mp4),
        ]));
    assert!(app.loop_anim_reopen_visible(Some(0), false));
    assert!(!app.loop_anim_reopen_visible(Some(1), false));
    app.loop_anim_index.mark_stale();
    assert!(
        !app.loop_anim_reopen_visible(Some(1), false),
        "stale loaded index retains its last snapshot"
    );
}

pub(super) mod gpu_tests {
    use super::*;
    use crate::loop_anim::draft_writer::LoopAnimDraftProcessOwner;
    use crate::ui_loop_anim::c2_tests::{gpu_tests::wait_phase, prepare_file};
    use crate::ui_loop_anim::canvas_tests::gpu_tests::render_state;

    fn start(app: &mut App, ctx: &egui::Context, output: &std::path::Path) {
        app.items = vec![GridItem::Video(output.to_owned())];
        app.visible_indices = vec![0];
        ctx.begin_pass(Default::default());
        app.open_loop_anim_reopen(ctx, Some(0), false);
        ctx.end_pass().drop_without_applying_deltas();
        assert!(app.loop_anim.is_some());
    }

    #[test]
    fn c3_reopen_first_draft_save_repaints_root_after_success_or_failure_without_new_open() {
        let render = render_state();
        for fail in [false, true] {
            let mut app = super::super::tests::app();
            let doc = prepare_file(&mut app);
            let data = crate::data_dir::get();
            let output = app.tmp.path().join("reopen.mp4");
            let mut recipe = store::test_recipe(doc.clone());
            recipe.doc.period_s = 4.;
            store::save_recipe(&data, &output, &recipe).unwrap();
            let writer_data = if fail {
                let path = app.tmp.path().join("blocked-writer-data");
                std::fs::write(&path, b"not a directory").unwrap();
                path
            } else {
                data.clone()
            };
            let (mut owner, release) = LoopAnimDraftProcessOwner::paused(writer_data);
            let writer = owner.client();
            let ctx = egui::Context::default();
            // Use exactly the production startup handoff; no New Read is made.
            app.install_loop_anim_draft_writer(Some(writer.clone()), &ctx);
            app.wgpu_render_state = Some(render.clone());
            start(&mut app, &ctx, &output);
            wait_phase(&mut app, &ctx, |p| matches!(p, LoopAnimPhase::Editing(_)));
            app.close_loop_anim(LoopAnimCloseReason::User);
            assert!(writer.is_busy());
            let (repaint, requests) = std::sync::mpsc::channel();
            ctx.set_repaint_observer(move |request| {
                if std::thread::current().name() == Some("loop-anim-drafts") {
                    let _ = repaint.send((request.viewport_id, request.delay));
                }
            });
            release.send(()).unwrap();
            assert_eq!(
                requests
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap(),
                (egui::ViewportId::ROOT, std::time::Duration::ZERO)
            );
            owner.shutdown_and_join();
            assert!(!writer.is_busy());
            if fail {
                app.poll_loop_anim_tail(&ctx);
                assert_eq!(
                    app.fs_feedback_toast.as_ref().unwrap().0,
                    crate::loop_anim::draft_writer::SAVE_FAILURE
                );
                assert!(writer.errors().is_empty(), "the failure was consumed once");
            } else {
                let saved = store::read_draft(&data, &opening::source_key(&doc.source), doc.source)
                    .unwrap()
                    .unwrap();
                assert_eq!(saved.period_s, recipe.doc.period_s);
                assert!(writer.errors().is_empty());
            }
        }
    }

    #[test]
    fn c3_reopen_adoption_restores_recipe_options_and_work_size_then_replaces_source_draft() {
        let render = render_state();
        let mut app = super::super::tests::app();
        let draft = prepare_file(&mut app);
        let data = crate::data_dir::get();
        let key = opening::source_key(&draft.source);
        store::save_draft(&data, &key, &draft).unwrap();
        let mut doc = draft.clone();
        doc.work_size = [4, 4];
        doc.period_s = 7.;
        let mut recipe = store::test_recipe(doc);
        recipe.export.repeats = 3;
        recipe.export.fps = 24;
        let output = app.tmp.path().join("reopen.mp4");
        store::save_recipe(&data, &output, &recipe).unwrap();
        let mut owner = LoopAnimDraftProcessOwner::start(data.clone()).unwrap();
        app.loop_anim_draft_writer = Some(owner.client());
        app.wgpu_render_state = Some(render);
        let ctx = egui::Context::default();
        start(&mut app, &ctx, &output);
        wait_phase(&mut app, &ctx, |p| matches!(p, LoopAnimPhase::Editing(_)));
        let session = &app.loop_anim.as_ref().unwrap().0;
        let LoopAnimPhase::Editing(edit) = &session.phase else {
            unreachable!()
        };
        assert_eq!(edit.doc.work_size, [4, 4]);
        assert_eq!(edit.doc.period_s, 7.);
        assert_eq!(edit.source.resolution(), [4, 4]);
        assert_eq!(edit.revision, 1);
        assert_ne!(edit.doc.basis.composed_hash, recipe.doc.basis.composed_hash);
        assert_eq!(edit.doc.basis.composed_size, [8, 8]);
        assert_eq!(session.export_options, recipe.export);
        assert_eq!(session.ui.aspect, recipe.export.aspect);
        assert!(matches!(
            session.ui.playback,
            Playback::Playing { position: 0., .. }
        ));
        assert!(edit.notice.contains("書き出したときから変わっています"));
        assert!(
            matches!(&session.origin, LoopAnimOrigin::Reopen { output_path, .. } if output_path == &output)
        );
        app.close_loop_anim(LoopAnimCloseReason::User);
        owner.shutdown_and_join();
        let saved = store::read_draft(&data, &key, draft.source)
            .unwrap()
            .unwrap();
        assert_eq!(saved.work_size, [4, 4]);
        assert_eq!(saved.period_s, 7.);
        assert_ne!(saved.basis, recipe.doc.basis);
    }

    #[test]
    fn c3_reopen_size_only_source_change_preserves_work_hash_and_updates_basis_after_adoption() {
        let render = render_state();
        let mut app = super::super::tests::app();
        let initial = prepare_file(&mut app);
        let data = crate::data_dir::get();
        let key = opening::source_key(&initial.source);
        let mut owner = LoopAnimDraftProcessOwner::start(data.clone()).unwrap();
        app.loop_anim_draft_writer = Some(owner.client());
        app.wgpu_render_state = Some(render.clone());
        let ctx = egui::Context::default();
        ctx.begin_pass(Default::default());
        app.open_loop_anim(&ctx, Some(0), false);
        ctx.end_pass().drop_without_applying_deltas();
        wait_phase(&mut app, &ctx, |phase| {
            matches!(phase, LoopAnimPhase::Editing(_))
        });
        let LoopAnimPhase::Editing(edit) = &app.loop_anim.as_ref().unwrap().0.phase else {
            unreachable!()
        };
        assert_eq!(edit.revision, 0);
        assert_eq!(edit.doc.work_size, [8, 8]);
        assert_eq!(edit.doc.basis.composed_size, [8, 8]);
        let captured_doc = (*edit.doc).clone();
        app.close_loop_anim(LoopAnimCloseReason::User);
        let deadline = Instant::now() + std::time::Duration::from_secs(30);
        while app.loop_anim_tail.is_some() {
            app.poll_loop_anim_tail(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(
            store::read_draft(&data, &key, captured_doc.source.clone())
                .unwrap()
                .is_none()
        );

        let mut recipe = store::test_recipe(captured_doc.clone());
        recipe.export.fps = 24;
        recipe.export.repeats = 2;
        let output = app.tmp.path().join("size-only.mp4");
        store::save_recipe(&data, &output, &recipe).unwrap();
        let CombineSourceRef::File { path } = &captured_doc.source.source else {
            unreachable!()
        };
        image::RgbaImage::from_pixel(16, 16, image::Rgba([40, 80, 120, 255]))
            .save(path)
            .unwrap();
        app.items = vec![GridItem::Video(output.clone())];
        app.visible_indices = vec![0];
        app.loop_anim_index_stale = true;
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        loop {
            app.poll_loop_anim_index(&ctx);
            if app.loop_anim_reopen_visible(Some(0), false) {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        start(&mut app, &ctx, &output);
        let mut modal = app.loop_anim.take().unwrap();
        let deadline = Instant::now() + std::time::Duration::from_secs(30);
        loop {
            assert!(
                store::read_draft(&data, &key, captured_doc.source.clone())
                    .unwrap()
                    .is_none(),
                "no draft replacement before adoption"
            );
            ctx.begin_pass(Default::default());
            app.poll_loop_anim_open(&mut modal.0, &ctx);
            modal.0.poll(&ctx, Some(&render));
            ctx.end_pass().drop_without_applying_deltas();
            if matches!(modal.0.phase, LoopAnimPhase::Editing(_)) {
                break;
            }
            assert!(
                !matches!(
                    modal.0.phase,
                    LoopAnimPhase::ChooseDraft { .. } | LoopAnimPhase::Loading(Loading::Failed(_))
                ),
                "same-aspect size change must adopt"
            );
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        let LoopAnimPhase::Editing(edit) = &modal.0.phase else {
            unreachable!()
        };
        assert_eq!(edit.doc.work_size, [8, 8]);
        assert_eq!(edit.source.resolution(), [8, 8]);
        assert_eq!(edit.doc.basis.composed_size, [16, 16]);
        assert_eq!(
            edit.doc.basis.composed_hash,
            captured_doc.basis.composed_hash
        );
        assert_eq!(edit.revision, 1);
        assert_eq!(modal.0.export_options, recipe.export);
        assert_eq!(modal.0.ui.aspect, recipe.export.aspect);
        assert!(edit.notice.contains("書き出したときから変わっています"));
        let adopted = (*edit.doc).clone();
        assert!(
            store::read_draft(&data, &key, captured_doc.source.clone())
                .unwrap()
                .is_none()
        );
        app.loop_anim = Some(modal);
        app.close_loop_anim(LoopAnimCloseReason::User);
        owner.shutdown_and_join();
        assert_eq!(
            store::read_draft(&data, &key, captured_doc.source).unwrap(),
            Some(adopted)
        );
        assert_eq!(store::read_recipe(&data, &output).unwrap(), Some(recipe));
    }

    #[test]
    fn c3_reopen_cancel_decode_failure_and_aspect_mismatch_preserve_previous_source_draft() {
        let render = render_state();
        for scenario in ["cancel", "decode", "aspect"] {
            let mut app = super::super::tests::app();
            let draft = prepare_file(&mut app);
            let data = crate::data_dir::get();
            let key = opening::source_key(&draft.source);
            store::save_draft(&data, &key, &draft).unwrap();
            let mut doc = draft.clone();
            doc.period_s = 7.;
            if scenario == "aspect" {
                doc.work_size = [8, 4];
            }
            let recipe = store::test_recipe(doc);
            let output = app.tmp.path().join("reopen.mp4");
            store::save_recipe(&data, &output, &recipe).unwrap();
            if scenario == "decode" {
                std::fs::write(
                    crate::image_combine::store::source_path(&draft.source.source),
                    b"broken image",
                )
                .unwrap();
            }
            let mut owner = LoopAnimDraftProcessOwner::start(data.clone()).unwrap();
            app.loop_anim_draft_writer = Some(owner.client());
            app.wgpu_render_state = Some(render.clone());
            let ctx = egui::Context::default();
            start(&mut app, &ctx, &output);
            if scenario != "cancel" {
                let mut modal = app.loop_anim.take().unwrap();
                let deadline = Instant::now() + std::time::Duration::from_secs(30);
                loop {
                    ctx.begin_pass(Default::default());
                    app.poll_loop_anim_open(&mut modal.0, &ctx);
                    modal.0.poll(&ctx, Some(&render));
                    ctx.end_pass().drop_without_applying_deltas();
                    match &modal.0.phase {
                        LoopAnimPhase::Loading(Loading::Failed(reason)) => {
                            if scenario == "aspect" {
                                assert_eq!(
                                    reason.as_str(),
                                    "元の画像の縦横比が作業したときと合わないため、マスクの位置を合わせられません。極端に細長い画像では、元の画像を変えていなくてもこうなることがあります"
                                );
                            }
                            break;
                        }
                        LoopAnimPhase::ChooseDraft { .. } | LoopAnimPhase::Editing(_) => {
                            panic!("output failure must never offer draft discard or adopt")
                        }
                        _ => {}
                    }
                    assert!(Instant::now() < deadline);
                    std::thread::yield_now();
                }
                assert!(modal.0.autosave.is_none());
                app.loop_anim = Some(modal);
            }
            app.close_loop_anim(LoopAnimCloseReason::User);
            owner.shutdown_and_join();
            assert_eq!(
                store::read_draft(&data, &key, draft.source.clone()).unwrap(),
                Some(draft)
            );
            assert_eq!(store::read_recipe(&data, &output).unwrap(), Some(recipe));
        }
    }
    #[test]
    fn c3_reopen_escape_before_ready_upload_never_adopts_or_replaces_source_draft() {
        let render = render_state();
        let mut app = super::super::tests::app();
        let draft = prepare_file(&mut app);
        let data = crate::data_dir::get();
        let key = opening::source_key(&draft.source);
        store::save_draft(&data, &key, &draft).unwrap();
        let mut exported = draft.clone();
        exported.period_s = 7.;
        let recipe = store::test_recipe(exported);
        let output = app.tmp.path().join("ready.mp4");
        store::save_recipe(&data, &output, &recipe).unwrap();
        let mut owner = LoopAnimDraftProcessOwner::start(data.clone()).unwrap();
        app.loop_anim_draft_writer = Some(owner.client());
        app.wgpu_render_state = Some(render);
        let ctx = egui::Context::default();
        start(&mut app, &ctx, &output);
        let mut modal = app.loop_anim.take().unwrap();
        let deadline = Instant::now() + std::time::Duration::from_secs(30);
        while matches!(modal.0.phase, LoopAnimPhase::Reading { .. }) {
            app.poll_loop_anim_open(&mut modal.0, &ctx);
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        let LoopAnimPhase::Loading(Loading::Source { mut plan, job }) = std::mem::replace(
            &mut modal.0.phase,
            LoopAnimPhase::Loading(Loading::Failed(String::new())),
        ) else {
            panic!("expected Loading source")
        };
        let (prepared, source) = job
            .rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap()
            .unwrap();
        drop(job);
        plan.request.source = source;
        modal.0.phase = LoopAnimPhase::Loading(Loading::Upload { plan, prepared });
        assert!(modal.0.autosave.is_none());
        app.loop_anim = Some(modal);
        #[cfg(windows)]
        crate::key_input::arm_test_synthetic_input(0xE1094, egui::ViewportId::ROOT);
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
            |ui| app.draw_loop_anim(ui.ctx()),
        )
        .drop_without_applying_deltas();
        assert!(app.loop_anim.is_none());
        owner.shutdown_and_join();
        assert_eq!(
            store::read_draft(&data, &key, draft.source.clone()).unwrap(),
            Some(draft)
        );
        assert_eq!(store::read_recipe(&data, &output).unwrap(), Some(recipe));
    }
}
