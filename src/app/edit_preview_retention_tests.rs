// A child of sidecar_restore to exercise its real coordinator without
// exposing production internals. Stage 1: these four regressions should be red on
// the old implementation; no replacement API is needed by the fixtures.

use super::*;

fn retention_wait_preview_idle(app: &App) {
    let service = app
        .edit_preview_cache
        .as_ref()
        .expect("real preview service");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while service.has_pending_commands() {
        assert!(
            std::time::Instant::now() < deadline,
            "preview worker stalled"
        );
        std::thread::yield_now();
    }
}

fn retention_preview_exists(app: &App, key: &str) -> bool {
    retention_wait_preview_idle(app);
    app.edit_preview_cache
        .as_ref()
        .unwrap()
        .db()
        .load(key, 1, 5, 8)
        .is_some()
}

#[test]
fn edit_preview_retention_a_self_sidecar_import_keeps_both_folders() {
    use crate::sidecar_import::{ImportFamilies, SidecarImportProbe, SidecarProbeFamilyOutcome};

    let (mut env, image, x_key) = crate::app::tests::phase_a_seed_shared_preview();
    image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
        .save(&image)
        .unwrap();
    let folder = env.tmp.path().to_path_buf();
    let data_dir = crate::data_dir::get();
    assert_eq!(
        data_dir, folder,
        "all stores must use the disposable profile"
    );
    let app = &mut env.app;
    let y_folder = folder.join("other-book");
    std::fs::create_dir_all(&y_folder).unwrap();
    let y_key = crate::adjustment_db::normalize_path(&y_folder.join("page.png"));
    app.edit_preview_cache.as_ref().unwrap().save(
        y_key.clone(),
        1,
        5,
        None,
        crate::page_dims::CanonicalPageDimensions::new(2, 2),
        None,
        Arc::new(egui::ColorImage::filled([2, 2], egui::Color32::BLUE)),
        None,
        None,
        1_000_000,
        None,
    );
    assert!(retention_preview_exists(app, &x_key), "X preview seeded");
    assert!(retention_preview_exists(app, &y_key), "Y preview seeded");

    let rel = image.file_name().unwrap().to_str().unwrap();
    let mut sidecar = crate::sidecar::SidecarFile::new(folder.clone());
    sidecar.set_mask(
        rel,
        crate::sidecar::SidecarMask::from_raw(
            &crate::mask_db::compress_mask(&[false; 4]),
            &[],
            2,
            2,
        ),
    );
    assert!(sidecar.flush_blocking());
    let crate::sidecar::SidecarImportLoad::Loaded(loaded) =
        crate::sidecar::SidecarFile::load_for_import(&folder)
    else {
        panic!("fixture sidecar must load")
    };
    let (_, source) = loaded.into_parts();
    let crate::sidecar::SidecarImportSource::Disk(old_token) = source else {
        panic!("fixture must have a disk token")
    };
    let folder_key = crate::adjustment_db::normalize_path(&folder);
    app.adjustment_db
        .as_ref()
        .unwrap()
        .sidecar_sync_upsert(&folder_key, old_token.sync_marker())
        .unwrap();

    // Model an mIV edit: both authoritative row and sidecar change, while
    // sidecar_sync still describes the preceding disk contents.
    app.mask_db
        .as_ref()
        .unwrap()
        .set(&x_key, &[true; 4], &[], 2, 2)
        .unwrap();
    sidecar.set_mask(
        rel,
        crate::sidecar::SidecarMask::from_raw(
            &crate::mask_db::compress_mask(&[true; 4]),
            &[],
            2,
            2,
        ),
    );
    assert!(sidecar.flush_blocking());
    let families = ImportFamilies {
        edits: true,
        tags: false,
    };
    let probe = crate::sidecar_import::probe(&folder, &data_dir, families, &AtomicBool::new(false));
    assert!(
        matches!(&probe, SidecarImportProbe::ImportRequired { result }
        if result.edits == SidecarProbeFamilyOutcome::ImportRequired),
        "stale own-edit marker must require edit import (the old global-clear route)"
    );
    assert_eq!(
        app.mask_db.as_ref().unwrap().get(&x_key, 2, 2),
        Some(vec![true; 4])
    );
    let mask_count = || -> i64 {
        rusqlite::Connection::open(data_dir.join("mask.db"))
            .unwrap()
            .query_row("SELECT COUNT(*) FROM masks", [], |row| row.get(0))
            .unwrap()
    };
    assert_eq!(
        mask_count(),
        1,
        "only the already-authoritative X row exists"
    );

    app.settings.sidecar_backup_enabled = true;
    app.settings.tag_sidecar_backup_enabled = false;
    app.fullscreen_idx = None;
    app.current_folder = Some(folder.clone());
    app.settings.last_folder = None;
    app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
    app.visible_indices = vec![0];
    app.details_order = vec![0];
    let (tx, _rx) = mpsc::channel::<ThumbMsg>();
    let now = std::time::Instant::now();
    assert!(
        app.begin_sidecar_restore(
            SidecarLoadContinuation {
                auto_aspect_reset_cause: crate::auto_aspect::AutoAspectResetCause::Reload,
                viewer_adoption: super::ViewerOpenAdoption::ContextContinuation,
                first_display_action: FirstDisplayAction::None,
                navigation_after_hydration: None,
                audio_art_prune: None,
                auto_aspect_seed: None,
                source_path: folder.clone(),
                source_is_directory: true,
                prepared_subfolder: None,
                prepared_page_edits: None,
                prepared_aggregate: None,
                catalog_existing_keys: HashSet::new(),
                video_items: Vec::new(),
                sli_seq: 0,
                sli_t0: now,
                items_len: 1,
                detached_physical: false,
                tx,
                cancel: Arc::new(AtomicBool::new(false)),
                restore_started_at: now,
                restore_intent: crate::app::StartupListIntent::PreservePresentation,
            },
            false
        )
        .is_ok()
    );
    let ctx = egui::Context::default();
    let deadline = now + std::time::Duration::from_secs(10);
    let mut saw_checking = false;
    let mut saw_running = false;
    while let Some(state) = app.sidecar_restore.as_ref() {
        saw_checking |= matches!(&state.phase, Phase::Checking(_));
        saw_running |= matches!(&state.phase, Phase::Running(_));
        assert!(
            std::time::Instant::now() < deadline,
            "restore did not resume"
        );
        app.poll_sidecar_restore(&ctx);
        std::thread::yield_now();
    }
    assert!(
        saw_checking && saw_running,
        "real probe and import worker must run"
    );
    assert_eq!(
        app.settings.last_folder.as_ref(),
        Some(&folder),
        "Resuming must run the load tail"
    );
    assert_eq!(mask_count(), 1, "self import must add zero edit rows");
    assert_eq!(
        app.mask_db.as_ref().unwrap().get(&x_key, 2, 2),
        Some(vec![true; 4])
    );
    assert!(
        matches!(crate::sidecar_import::probe(
        &folder, &data_dir, families, &AtomicBool::new(false)),
        SidecarImportProbe::Current { result, .. }
            if result.edits == SidecarProbeFamilyOutcome::AlreadySynchronized),
        "import must succeed and advance the marker before checking retention"
    );
    // Evaluate both reads before asserting, so the unrelated-folder loss is
    // visible in the failure even when X has also been cleared.
    let retained = (
        retention_preview_exists(app, &x_key),
        retention_preview_exists(app, &y_key),
    );
    assert_eq!(
        retained,
        (true, true),
        "編集プレビューが無い: self import deleted X or unrelated Y"
    );
}

fn retention_spread_fixture() -> crate::app::tests::phase_c_support::AppTestEnv {
    use crate::app::{EditResultEntry, FsCacheEntry};
    let (mut env, _, _) = crate::app::tests::phase_a_seed_shared_preview();
    let folder = env.tmp.path().join("spread-book");
    std::fs::create_dir_all(&folder).unwrap();
    let ctx = egui::Context::default();
    let app = &mut env.app;
    app.current_folder = Some(folder.clone());
    app.items = (0..6)
        .map(|idx| GridItem::Image(folder.join(format!("{idx}.png"))))
        .collect();
    app.visible_indices = (0..6).collect();
    app.details_order = app.visible_indices.clone();
    app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; 6];
    app.image_metas = vec![Some((1, 5)); 6];
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    app.reading_flow = crate::settings::ReadingFlow::Paged;
    app.fullscreen_idx = Some(0);
    app.settings.page_turn_animation_enabled = false;
    app.settings.prefetch_forward = 0;
    app.settings.prefetch_back = 0;
    app.settings.sidecar_backup_enabled = false;
    app.settings.tag_sidecar_backup_enabled = false;
    app.editing_addon_declined_session = true;
    app.comic_font_registry_loaded = true;
    app.comic_fonts.seed_for_test(
        Some(Arc::new(comic_core::FontSet::new())),
        Default::default(),
    );
    for idx in 0..6 {
        let pixels = Arc::new(egui::ColorImage::filled([4, 6], egui::Color32::WHITE));
        if let GridItem::Image(path) = &app.items[idx] {
            image::RgbaImage::from_pixel(4, 6, image::Rgba([255, 255, 255, 255]))
                .save(path)
                .unwrap();
        }
        app.fs_cache.insert(
            idx,
            FsCacheEntry::Static {
                pdf_rerender_failures: Vec::new(),
                pdf_metadata: None,
                tex: ctx.load_texture(
                    format!("retention-{idx}"),
                    pixels.clone(),
                    Default::default(),
                ),
                pixels: pixels.clone(),
                source_dims: Some([4, 6]),
                load_seq: 0,
                animation: crate::fs_animation::StaticAnimationState::Still,
            },
        );
        app.edit_result_cache.insert(
            app.current_edit_result_key(idx),
            EditResultEntry::raster(pixels, None),
        );
        app.rotation_cache
            .insert(idx, crate::rotation_db::Rotation::None);
    }
    app.viewer_navigation_caches.invalidate();
    assert_eq!(
        app.spread_display_composition_for_anchor(0)
            .navigation_pages(),
        &[0, 1]
    );
    env
}

fn retention_seed_partner_edit(app: &mut App) -> String {
    app.mask_pages.insert(1);
    let edit_key = app.current_edit_result_key(1);
    app.edit_result_cache.insert(
        edit_key,
        crate::app::EditResultEntry::raster(
            Arc::new(egui::ColorImage::filled([4, 6], egui::Color32::RED)),
            None,
        ),
    );
    assert!(app.edit_result_cache.contains_key(&edit_key));
    assert_eq!(app.fullscreen_idx, Some(0));
    assert!(!app.mask_pages.contains(&0));
    assert!(
        matches!(
            app.snapshot_edit_preview_close_update(1),
            Some(crate::app::EditPreviewCloseUpdate::Save { .. })
        ),
        "partner must be eligible for Save before the tested boundary"
    );
    let key = app.page_path_key(1).unwrap();
    assert!(
        !retention_preview_exists(app, &key),
        "partner preview starts absent"
    );
    key
}

#[test]
fn edit_preview_retention_g1_close_saves_edited_spread_partner() {
    let mut app = retention_spread_fixture();
    let key = retention_seed_partner_edit(&mut app);
    app.close_fullscreen();
    assert!(app.fullscreen_idx.is_none(), "close must complete");
    assert!(
        retention_preview_exists(&app, &key),
        "編集プレビューが無い: close saved only anchor 0, omitting edited partner 1"
    );
}

#[test]
fn edit_preview_retention_g2_page_change_saves_edited_spread_partner() {
    let mut app = retention_spread_fixture();
    let key = retention_seed_partner_edit(&mut app);
    app.open_fullscreen(2, crate::app::HistoryTrigger::UserChosen);
    assert_eq!(app.fullscreen_idx, Some(2), "page change must complete");
    assert!(
        retention_preview_exists(&app, &key),
        "編集プレビューが無い: page change saved only anchor 0, omitting edited partner 1"
    );
}

#[test]
fn edit_preview_retention_g3_annotation_exit_saves_partner_outside_restored_pair() {
    let mut env = retention_spread_fixture();
    let app = &mut env.app;
    // Same accepted step-action fixture as ui_fullscreen/spread_step_tests.rs.
    let mut action = crate::ui_fullscreen::FsKeyAction::default();
    app.queue_spread_step_action(0, 1, &mut action);
    assert_eq!(
        action.page_nav.nav,
        crate::ui_fullscreen::FsPageNav::Target(1)
    );
    app.fullscreen_idx = Some(1);
    assert_eq!(app.spread_step.unwrap().start_idx, 1);
    assert_eq!(
        app.spread_display_composition_for_anchor(1)
            .navigation_pages(),
        &[1, 2]
    );
    app.enter_text_mode(1);
    assert!(app.text_mode, "real annotation entry must succeed");
    assert_eq!(app.spread_mode, crate::settings::SpreadMode::Single);
    assert!(app.spread_step.is_none());
    let pivot = app
        .text_spread_ctx
        .expect("entry must retain the stepped pair");
    assert_eq!(pivot.pair, (1, 2));
    assert_eq!(pivot.navigation_anchor_idx, 1);
    app.switch_text_target_in_spread(2);
    assert_eq!(
        app.fullscreen_idx,
        Some(2),
        "edit the partner through the real tool switch"
    );
    let key = app.page_path_key(2).unwrap();
    let objects = vec![comic_core::AnnotationObject::new_bubble(
        1,
        (2.0, 3.0),
        comic_core::BubbleObject {
            shape: comic_core::BubbleShape::RoundRect {
                half_w: 1.0,
                half_h: 1.0,
                corner_px: 0.0,
            },
            fill: Some(comic_core::Rgba::new(255, 0, 0, 255)),
            auto_size: false,
            ..Default::default()
        },
    )];
    app.save_comic_objects(2, &key, &objects);
    let edit_key = app.current_edit_result_key(2);
    app.edit_result_cache.insert(
        edit_key,
        crate::app::EditResultEntry::raster(
            Arc::new(egui::ColorImage::filled([4, 6], egui::Color32::WHITE)),
            None,
        ),
    );
    assert!(app.comic_pages.contains(&2));
    assert!(!app.comic_pages.contains(&0) && !app.comic_pages.contains(&1));
    assert!(
        matches!(
            app.snapshot_edit_preview_close_update(2),
            Some(crate::app::EditPreviewCloseUpdate::Save { .. })
        ),
        "font-free annotation and current resident result must be saveable"
    );
    assert!(
        !retention_preview_exists(app, &key),
        "edit invalidation must finish before exit"
    );
    app.reset_text_mode();
    assert!(!app.text_mode && app.text_spread_ctx.is_none());
    assert_eq!(app.fullscreen_idx, Some(1));
    assert_eq!(app.spread_mode, crate::settings::SpreadMode::Ltr);
    assert!(
        app.spread_step.is_none(),
        "step must not be resurrected by tool exit"
    );
    assert_eq!(
        app.spread_display_composition_for_anchor(1)
            .navigation_pages(),
        &[0, 1]
    );
    assert!(
        app.edit_result_cache
            .contains_key(&app.current_edit_result_key(2))
    );
    assert_eq!(
        app.comic_db.as_ref().unwrap().get(&key).unwrap(),
        objects,
        "real exit must commit the annotation"
    );
    app.close_fullscreen();
    assert!(app.fullscreen_idx.is_none());
    assert!(
        retention_preview_exists(app, &key),
        "編集プレビューが無い: tool exit lost page 2 before close of restored pair [0,1]"
    );
}
