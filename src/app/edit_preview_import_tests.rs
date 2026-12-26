//! Import regressions use the real commit/cache workers and disposable stores.
use super::*;
#[cfg(windows)]
use crate::grid_item::ThumbnailState;
#[cfg(windows)]
use crate::thumb_loader::ThumbLoadOrigin;
use std::time::{Duration, Instant};

fn wait_idle(app: &App) {
    let cache = app.edit_preview_cache.as_ref().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while cache.has_pending_commands() {
        assert!(Instant::now() < deadline, "preview worker stalled");
        std::thread::yield_now();
    }
}

fn seed_preview(app: &App, key: &str) {
    app.edit_preview_cache.as_ref().unwrap().save(
        key.to_owned(),
        1,
        5,
        None,
        crate::page_dims::CanonicalPageDimensions::new(2, 2),
        None,
        Arc::new(egui::ColorImage::filled([2, 2], egui::Color32::RED)),
        None,
        None,
        1_000_000,
        None,
    );
}

fn preview_exists(app: &App, key: &str) -> bool {
    // No wait here: callers test the ordering of the worker result itself.
    app.edit_preview_cache
        .as_ref()
        .unwrap()
        .db()
        .load(key, 1, 5, 8)
        .is_some()
}

fn import_state(app: &App, folder: PathBuf) -> SidecarRestoreState {
    SidecarRestoreState {
        checking_relay: None,
        common: Common {
            modal_observation: SidecarModalObservation::default(),
            request_id: 1,
            started_at: Instant::now(),
            target_context: app.projected_viewer_context_id(),
            items_generation: app.items_generation,
            folder: folder.clone(),
            data_dir: crate::data_dir::get(),
            families: crate::sidecar_import::ImportFamilies {
                edits: true,
                tags: false,
            },
            tag_item_keys: Vec::new(),
            source_path: Some(folder),
            continuation: ContinuationOwner::Discarded {
                cancel: Arc::new(AtomicBool::new(false)),
            },
            deferred_fullscreen: None,
            favorite_failures: Vec::new(),
            warning: None,
            source_change_reprobe: false,
            book_restore: None,
            clear_sidecar_cache_after_flush: false,
            effects: RestoreEffects::default(),
        },
        phase: Phase::Resuming,
    }
}

fn run_import(app: &mut App, folder: PathBuf) -> RestoreTerminal {
    let mut state = import_state(app, folder);
    let Phase::Running(running) =
        app.sidecar_restore_start_running(&mut state, RequiredAction::Import { edits: true })
    else {
        panic!("import must start")
    };
    restore_terminal(running.rx.recv_timeout(Duration::from_secs(10)).unwrap())
}

#[test]
fn edit_preview_import_missing_service_after_probe_preserves_delta_and_warns() {
    let mut env = crate::app::tests::phase_c_support::setup_app();
    let folder = env.tmp.path().join("changed-after-probe");
    std::fs::create_dir_all(&folder).unwrap();
    let mut sidecar = crate::sidecar::SidecarFile::new(folder.clone());
    sidecar.set_mask(
        "page.png",
        crate::sidecar::SidecarMask::from_raw(
            &crate::mask_db::compress_mask(&[true; 4]),
            &[],
            2,
            2,
        ),
    );
    assert!(sidecar.flush_blocking());
    env.edit_preview_cache = None;
    let mut state = import_state(&env, folder.clone());
    // Probe admitted a tag-only import; commit now observes a new edit row.
    let Phase::Running(running) =
        env.sidecar_restore_start_running(&mut state, RequiredAction::Import { edits: false })
    else {
        panic!("the already-admitted import must start")
    };
    let result = running.rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(matches!(&result, RunningWorkerResult::Warning(_, warning)
        if warning.contains("編集プレビューを消せませんでした")));
    let terminal = restore_terminal(result);
    assert_eq!(
        terminal.effects.edit_delta.masked,
        vec![crate::adjustment_db::normalize_path(
            &folder.join("page.png")
        )]
    );
    assert!(terminal.warning.is_some());
}

#[test]
fn edit_preview_import_b_commit_result_follows_targeted_invalidation_for_image_zip_pdf() {
    for relative in ["page.png", "book.zip::page.png", "book.pdf::page_0"] {
        let mut env = crate::app::tests::phase_c_support::setup_app();
        let folder = env.tmp.path().join("book");
        std::fs::create_dir_all(&folder).unwrap();
        let key = format!(
            "{}/{relative}",
            crate::adjustment_db::normalize_path(&folder)
        );
        let neighbor = format!(
            "{}/other.png",
            crate::adjustment_db::normalize_path(&folder)
        );
        let unrelated =
            crate::adjustment_db::normalize_path(&env.tmp.path().join("other-book/page.png"));
        for candidate in [&key, &neighbor, &unrelated] {
            seed_preview(&env, candidate);
        }
        wait_idle(&env);
        let mut sidecar = crate::sidecar::SidecarFile::new(folder.clone());
        sidecar.set_export_crop(
            relative,
            crate::export_crop::CropSettings {
                rect: crate::export_crop::CropRect {
                    min_x: 0.0,
                    min_y: 0.0,
                    max_x: 1.0,
                    max_y: 1.0,
                },
                aspect_mode: crate::export_crop::CropAspectMode::Keep,
                source_size: Some([2, 2]),
            },
        );
        assert!(sidecar.flush_blocking());
        // A Save queued before commit invalidation must not resurrect the old row (B2).
        seed_preview(&env, &key);
        let terminal = run_import(&mut env, folder);
        assert!(terminal.warning.is_none(), "{:?}", terminal.warning);
        assert_eq!(terminal.effects.edit_delta.cropped, vec![key.clone()]);
        assert!(
            !preview_exists(&env, &key),
            "result preceded invalidation: {relative}"
        );
        assert!(preview_exists(&env, &neighbor));
        assert!(preview_exists(&env, &unrelated));
        wait_idle(&env);
        assert!(
            !preview_exists(&env, &key),
            "earlier Save resurrected imported preview"
        );
    }
}

#[cfg(windows)]
fn loaded_context(app: &mut App, ctx: &egui::Context, key: &str, parent: bool) {
    let texture = ctx.load_texture(
        "import-preview",
        egui::ColorImage::filled([1, 1], egui::Color32::WHITE),
        Default::default(),
    );
    app.items = vec![
        if parent {
            GridItem::Folder(PathBuf::from("parent"))
        } else {
            GridItem::Image(PathBuf::from(key))
        },
        GridItem::Image(PathBuf::from("unrelated.png")),
    ];
    app.image_metas = vec![None; 2];
    app.thumbnails = (0..2)
        .map(|_| {
            ThumbnailState::loaded_raster(
                texture.clone(),
                ThumbLoadOrigin::FinalCache,
                true,
                64,
                crate::source_coverage::SourceCoverage::FullSource,
                Some((1, 1)),
                None,
            )
        })
        .collect();
    app.thumb_edit_preview_keys.insert(0, key.to_owned());
    app.thumb_edit_preview_keys
        .insert(1, "unrelated.png".into());
}

#[cfg(windows)]
fn assert_only_target_evicted(app: &App) {
    assert!(matches!(app.thumbnails[0], ThumbnailState::Evicted));
    assert!(matches!(app.thumbnails[1], ThumbnailState::Loaded { .. }));
}

#[cfg(windows)]
#[test]
fn edit_preview_import_c_adjusted_preserves_preview_refreshes_regular_and_pinned_in_every_context()
{
    for parent in [false, true] {
        let mut env = crate::app::tests::phase_c_support::setup_app();
        let folder = env.tmp.path().join("book");
        std::fs::create_dir_all(&folder).unwrap();
        let key = crate::adjustment_db::normalize_path(&folder.join("page.png"));
        seed_preview(&env, &key);
        wait_idle(&env);
        let mut sidecar = crate::sidecar::SidecarFile::new(folder.clone());
        let mut params = crate::adjustment::AdjustParams::default();
        params.brightness = 0.25;
        sidecar.set_adjust("page.png", params);
        assert!(sidecar.flush_blocking());
        let terminal = run_import(&mut env, folder);
        assert!(terminal.warning.is_none(), "{:?}", terminal.warning);
        assert_eq!(terminal.effects.edit_delta.adjusted, vec![key.clone()]);
        assert!(preview_exists(&env, &key));
        let ctx = egui::Context::default();
        let app = &mut env.app;
        let install = |owner: &mut App| {
            loaded_context(owner, &ctx, &key, parent);
            if !parent {
                // Regular image cells resolve their page from items, without a pinned key.
                owner.thumb_edit_preview_keys.clear();
            }
            for idx in 0..2 {
                owner.thumb_adjust_tex.insert(
                    idx,
                    ctx.load_texture(
                        format!("import-adjust-{idx}"),
                        egui::ColorImage::filled([1, 1], egui::Color32::RED),
                        Default::default(),
                    ),
                );
            }
        };
        let assert_refreshed = |owner: &App| {
            assert!(!owner.thumb_adjust_tex.contains_key(&0));
            assert!(owner.thumb_adjust_tex.contains_key(&1));
            if parent {
                assert_only_target_evicted(owner);
            } else {
                assert!(
                    owner
                        .thumbnails
                        .iter()
                        .all(|thumb| matches!(thumb, ThumbnailState::Loaded { .. }))
                );
            }
        };
        install(app);
        let first = app.build_window_context_for_test(911, |owner| install(owner));
        let second = app.build_window_context_for_test(912, |owner| install(owner));
        app.with_viewer_context(first, |mounted| {
            mounted.apply_sidecar_restore_global_effects(terminal.effects);
            assert_refreshed(mounted);
        })
        .unwrap();
        assert_refreshed(app);
        app.with_viewer_context(second, |owner| assert_refreshed(owner))
            .unwrap();
        assert!(preview_exists(app, &key));
    }
}

#[cfg(windows)]
#[test]
fn edit_preview_import_e_event_reaches_mounted_and_at_rest_and_rejects_old_epoch() {
    let mut env = crate::app::tests::phase_c_support::setup_app();
    let key = "c:/book/page.png";
    seed_preview(&env, key);
    wait_idle(&env);
    // Drain Saved before installing the Loaded fixtures.
    let ctx = egui::Context::default();
    env.poll_edit_preview_cache(&ctx);
    let old_epoch = env.edit_preview_cache.as_ref().unwrap().epoch();
    let app = &mut env.app;
    loaded_context(app, &ctx, key, false);
    let first =
        app.build_window_context_for_test(913, |owner| loaded_context(owner, &ctx, key, false));
    let second =
        app.build_window_context_for_test(914, |owner| loaded_context(owner, &ctx, key, false));
    let ack = app
        .edit_preview_cache
        .as_ref()
        .unwrap()
        .invalidator()
        .delete_imported(vec![key.to_owned()])
        .unwrap();
    ack.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
    let new_epoch = app.edit_preview_cache.as_ref().unwrap().epoch();
    assert_ne!(old_epoch, new_epoch);
    app.with_viewer_context(first, |mounted| {
        mounted.poll_edit_preview_cache(&ctx);
        assert_only_target_evicted(mounted);
        mounted
            .requested
            .insert_with_edit_preview_epoch(0, false, Some(old_epoch));
        assert!(mounted.reject_stale_edit_preview_thumbnail_result(
            0,
            ThumbLoadOrigin::EditPreviewCache { epoch: old_epoch }
        ));
        assert!(!mounted.requested.contains_key(&0));
        mounted
            .requested
            .insert_with_edit_preview_epoch(0, false, Some(new_epoch));
        assert!(mounted.reject_stale_edit_preview_thumbnail_result(
            0,
            ThumbLoadOrigin::EditPreviewCache { epoch: old_epoch }
        ));
        assert!(
            mounted
                .requested
                .owner_matches_edit_preview_epoch(0, new_epoch)
        );
        assert!(!mounted.reject_stale_edit_preview_thumbnail_result(
            0,
            ThumbLoadOrigin::EditPreviewCache { epoch: new_epoch }
        ));
    })
    .unwrap();
    assert_only_target_evicted(app);
    app.with_viewer_context(second, |owner| assert_only_target_evicted(owner))
        .unwrap();
}

fn live_continuation(folder: PathBuf) -> SidecarLoadContinuation {
    let (tx, _rx) = mpsc::channel();
    SidecarLoadContinuation {
        auto_aspect_reset_cause: crate::auto_aspect::AutoAspectResetCause::Reload,
        viewer_adoption: super::ViewerOpenAdoption::ContextContinuation,
        first_display_action: FirstDisplayAction::None,
        navigation_after_hydration: None,
        audio_art_prune: None,
        auto_aspect_seed: None,
        source_path: folder,
        source_is_directory: true,
        prepared_subfolder: None,
        prepared_page_edits: None,
        prepared_aggregate: None,
        catalog_existing_keys: HashSet::new(),
        video_items: Vec::new(),
        sli_seq: 0,
        sli_t0: Instant::now(),
        items_len: 0,
        detached_physical: false,
        tx,
        cancel: Arc::new(AtomicBool::new(false)),
        restore_started_at: Instant::now(),
        restore_intent: crate::app::StartupListIntent::PreservePresentation,
    }
}

#[test]
fn edit_preview_import_f_disconnected_commit_clears_before_live_and_discarded_recovery_result() {
    for live in [true, false] {
        let mut env = crate::app::tests::phase_c_support::setup_app();
        let folder = env.tmp.path().join("book");
        std::fs::create_dir_all(&folder).unwrap();
        let key = crate::adjustment_db::normalize_path(&folder.join("page.png"));
        let unrelated = "c:/other-book/page.png";
        seed_preview(&env, &key);
        seed_preview(&env, unrelated);
        wait_idle(&env);
        let app = &mut env.app;
        app.current_folder = Some(folder.clone());
        app.items.clear();
        let mut state = import_state(app, folder.clone());
        if live {
            state.common.continuation = ContinuationOwner::Live(live_continuation(folder));
        }
        let (tx, rx) = mpsc::channel();
        drop(tx);
        state.phase = Phase::Running(Running { rx });
        app.sidecar_restore = Some(Box::new(state));
        // Prevent the real cache worker from completing Clear. Clone the DB owner so
        // holding its lock does not borrow App across the production polling path.
        let preview_db = app.edit_preview_cache.as_ref().unwrap().db();
        let clear_gate = preview_db.lock_for_test();
        let ctx = egui::Context::default();
        app.poll_sidecar_restore(&ctx);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !app
            .edit_preview_cache
            .as_ref()
            .unwrap()
            .has_pending_commands()
        {
            assert!(Instant::now() < deadline, "recovery did not queue Clear");
            std::thread::yield_now();
        }
        let state = app
            .sidecar_restore
            .as_mut()
            .expect("recovery remains pending");
        let Phase::CacheRefreshing(refreshing) = &mut state.phase else {
            panic!("disconnection must start recovery: live={live}")
        };
        assert!(
            matches!(refreshing.rx.try_recv(), Err(mpsc::TryRecvError::Empty)),
            "recovery completed while Clear was blocked: live={live}"
        );
        drop(clear_gate);
        let result = refreshing.rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(
            !preview_exists(app, &key),
            "recovery result preceded clear ACK: live={live}"
        );
        assert!(
            !preview_exists(app, unrelated),
            "unknown delta must clear all folders"
        );
        assert!(result.recovered_db_state.as_ref().unwrap().is_ok());
        // Deliver the actual worker completion through the production poll path.
        let (tx, rx) = mpsc::channel();
        assert!(tx.send(result).is_ok());
        if let Phase::CacheRefreshing(refreshing) = &mut app.sidecar_restore.as_mut().unwrap().phase
        {
            refreshing.rx = rx;
        }
        app.poll_sidecar_restore(&ctx);
        assert!(
            app.sidecar_restore
                .as_ref()
                .is_none_or(|state| !matches!(state.phase, Phase::CacheRefreshing(_)))
        );
    }
}
