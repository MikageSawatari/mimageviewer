// A child of sidecar_restore to exercise its real coordinator without
// exposing production internals. Stage 1: these four regressions should be red on
// the old implementation; no replacement API is needed by the fixtures.

use super::*;

#[test]
fn edit_preview_1334_removed_family_skips_stale_context() {
    for family in [
        RetentionEditFamily::Crop,
        RetentionEditFamily::LocalAdjust,
        RetentionEditFamily::Mask,
        RetentionEditFamily::Conceal,
    ] {
        let mut env = retention_spread_fixture();
        let app = &mut env.app;
        let key = app.page_path_key(0).unwrap();
        family.set_context(app, true);
        family.set_global(app, &key, false);
        assert!(
            matches!(app.snapshot_edit_preview_close_update(0),
            Some(crate::app::EditPreviewCloseUpdate::Skip { observation })
                if observation.outcome == crate::app::EditPreviewCloseOutcome::SkipStaleContextEditingState),
            "removed family must not Save: {family:?}"
        );
    }
}

#[test]
fn edit_preview_1334_matching_family_still_saves() {
    for family in [
        RetentionEditFamily::Crop,
        RetentionEditFamily::LocalAdjust,
        RetentionEditFamily::Mask,
        RetentionEditFamily::Conceal,
    ] {
        let mut env = retention_spread_fixture();
        let app = &mut env.app;
        let key = app.page_path_key(0).unwrap();
        family.set_context(app, true);
        family.set_global(app, &key, true);
        assert!(
            matches!(
                app.snapshot_edit_preview_close_update(0),
                Some(crate::app::EditPreviewCloseUpdate::Save { .. })
            ),
            "{family:?}"
        );
    }
}

fn edit_preview_1334_loaded(ctx: &egui::Context, preview: bool) -> ThumbnailState {
    ThumbnailState::loaded_raster(
        ctx.load_texture(
            "1334",
            egui::ColorImage::filled([4, 6], egui::Color32::WHITE),
            Default::default(),
        ),
        crate::thumb_loader::ThumbLoadOrigin::FinalCache,
        preview,
        6,
        crate::source_coverage::SourceCoverage::FullSource,
        Some((4, 6)),
        None,
    )
}

#[test]
fn edit_preview_1334_unedited_raw_finishes_without_eviction() {
    let mut env = retention_spread_fixture();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    let key = app.page_path_key(0).unwrap();
    app.thumbnails[0] = edit_preview_1334_loaded(&ctx, false);
    app.edit_preview_refresh_pending.insert(
        key.clone(),
        std::time::Instant::now() + std::time::Duration::from_secs(10),
    );
    app.reconcile_edit_preview_refreshes(&ctx);
    assert!(!app.edit_preview_refresh_pending.contains_key(&key));
    assert!(matches!(
        app.thumbnails[0],
        ThumbnailState::Loaded {
            from_edit_preview: false,
            ..
        }
    ));
}

#[test]
fn edit_preview_1334_edited_raw_reloads_until_preview_arrives() {
    let mut env = retention_spread_fixture();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    let key = app.page_path_key(0).unwrap();
    app.mask_pages.insert(0);
    app.mask_page_keys.insert(key.clone());
    app.thumbnails[0] = edit_preview_1334_loaded(&ctx, false);
    app.edit_preview_refresh_pending.insert(
        key.clone(),
        std::time::Instant::now() + std::time::Duration::from_secs(10),
    );
    app.reconcile_edit_preview_refreshes(&ctx);
    assert!(app.edit_preview_refresh_pending.contains_key(&key));
    assert!(matches!(app.thumbnails[0], ThumbnailState::Evicted));
    app.thumbnails[0] = edit_preview_1334_loaded(&ctx, true);
    app.reconcile_edit_preview_refreshes(&ctx);
    assert!(!app.edit_preview_refresh_pending.contains_key(&key));
    assert!(matches!(
        app.thumbnails[0],
        ThumbnailState::Loaded {
            from_edit_preview: true,
            ..
        }
    ));
}

#[test]
fn edit_preview_1334_shared_key_waits_for_page_and_manual_parent() {
    let mut env = retention_spread_fixture();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    let key = app.page_path_key(0).unwrap();
    app.items[1] = GridItem::Folder(app.current_folder.clone().unwrap());
    // The request builder pins a manually selected parent's preview to its page key.
    app.thumb_edit_preview_keys.insert(1, key.clone());
    app.mask_pages.insert(0);
    app.mask_page_keys.insert(key.clone());
    assert_eq!(app.thumbnail_indices_for_edit_preview_key(&key), vec![0, 1]);
    app.edit_preview_refresh_pending.insert(
        key.clone(),
        std::time::Instant::now() + std::time::Duration::from_secs(10),
    );
    app.thumbnails[0] = edit_preview_1334_loaded(&ctx, true);
    app.thumbnails[1] = edit_preview_1334_loaded(&ctx, false);
    app.reconcile_edit_preview_refreshes(&ctx);
    assert!(app.edit_preview_refresh_pending.contains_key(&key));
    assert!(matches!(app.thumbnails[1], ThumbnailState::Evicted));
    app.thumbnails[0] = edit_preview_1334_loaded(&ctx, true);
    app.thumbnails[1] = edit_preview_1334_loaded(&ctx, true);
    app.reconcile_edit_preview_refreshes(&ctx);
    assert!(!app.edit_preview_refresh_pending.contains_key(&key));
    assert!(app.thumbnails[..2].iter().all(|state| matches!(
        state,
        ThumbnailState::Loaded {
            from_edit_preview: true,
            ..
        }
    )));
}

#[derive(Clone, Copy, Debug)]
enum RetentionEditFamily {
    LocalAdjust,
    Mask,
    Conceal,
    Crop,
}

impl RetentionEditFamily {
    fn set_global(self, app: &mut App, key: &str, present: bool) {
        let keys = match self {
            Self::LocalAdjust => &mut app.local_adjust_page_keys,
            Self::Mask => &mut app.mask_page_keys,
            Self::Conceal => &mut app.conceal_page_keys,
            Self::Crop => &mut app.export_crop_page_keys,
        };
        if present {
            keys.insert(key.to_owned());
        } else {
            keys.remove(key);
        }
    }

    fn set_context(self, app: &mut App, present: bool) {
        let pages = match self {
            Self::LocalAdjust => &mut app.local_adjust_pages,
            Self::Mask => &mut app.mask_pages,
            Self::Conceal => &mut app.conceal_pages,
            Self::Crop => &mut app.export_crop_pages,
        };
        if present {
            pages.insert(0);
        } else {
            pages.remove(&0);
        }
    }
}

#[test]
fn edit_preview_retention_global_family_missing_from_context_skips_without_touching_preview() {
    for family in [
        RetentionEditFamily::LocalAdjust,
        RetentionEditFamily::Mask,
        RetentionEditFamily::Conceal,
        RetentionEditFamily::Crop,
    ] {
        // Both the no-own-edit route and an otherwise saveable completed result
        // must reject a missing global family before the ordinary no-edits check.
        for other_own_edit in [false, true] {
            let mut env = retention_spread_fixture();
            let app = &mut env.app;
            let key = app.page_path_key(0).unwrap();
            app.edit_preview_cache.as_ref().unwrap().save(
                key.clone(),
                1,
                5,
                None,
                crate::page_dims::CanonicalPageDimensions::new(4, 6),
                None,
                Arc::new(egui::ColorImage::filled([4, 6], egui::Color32::RED)),
                None,
                None,
                1_000_000,
                None,
            );
            retention_wait_preview_idle(app);
            let before = app
                .edit_preview_cache
                .as_ref()
                .unwrap()
                .db()
                .load(&key, 1, 5, 8)
                .unwrap()
                .image
                .pixels()
                .to_vec();
            while app.edit_preview_cache.as_ref().unwrap().try_recv().is_ok() {}
            family.set_global(app, &key, true);
            if other_own_edit {
                match family {
                    RetentionEditFamily::Mask => {
                        app.conceal_pages.insert(0);
                        app.conceal_page_keys.insert(key.clone());
                    }
                    _ => {
                        app.mask_pages.insert(0);
                        app.mask_page_keys.insert(key.clone());
                    }
                }
            }
            let update = app.snapshot_edit_preview_close_update(0);
            assert!(
                matches!(&update,
                    Some(crate::app::EditPreviewCloseUpdate::Skip { observation })
                        if observation.outcome == crate::app::EditPreviewCloseOutcome::SkipStaleContextEditingState
                ),
                "missing family must Skip: {family:?} other_own_edit={other_own_edit}"
            );
            app.enqueue_edit_preview_close_update(update);
            retention_wait_preview_idle(app);
            assert_eq!(
                app.edit_preview_cache
                    .as_ref()
                    .unwrap()
                    .db()
                    .load(&key, 1, 5, 8)
                    .unwrap()
                    .image
                    .pixels()
                    .to_vec(),
                before
            );
            assert!(
                app.edit_preview_cache.as_ref().unwrap().try_recv().is_err(),
                "Skip must neither save nor delete the shared preview"
            );

            family.set_context(app, true);
            assert!(
                matches!(
                    app.snapshot_edit_preview_close_update(0),
                    Some(crate::app::EditPreviewCloseUpdate::Save { .. })
                ),
                "matching context family must Save: {family:?}"
            );
            family.set_global(app, &key, false);
            assert!(
                matches!(
                    app.snapshot_edit_preview_close_update(0),
                    Some(crate::app::EditPreviewCloseUpdate::Skip { observation })
                        if observation.outcome == crate::app::EditPreviewCloseOutcome::SkipStaleContextEditingState
                ),
                "removed family must Skip until the context adopts deletion: {family:?}"
            );
        }
    }
}

#[cfg(windows)]
fn retention_import_crop_in_sibling(app: &mut App, folder: PathBuf) {
    let sibling = retention_import_in_sibling(app, folder.clone(), |_| {});
    app.with_viewer_context(sibling, |mounted| {
        assert!(mounted.export_crop_pages.contains(&1));
        assert!(mounted.export_crop_page_settings.contains_key(&1));
        assert_eq!(mounted.settings.last_folder.as_ref(), Some(&folder));
    })
    .unwrap();
}

// Hold the real worker result after its acknowledged Delete, without letting the
// UI coordinator adopt it. The callback runs in the original viewer context.
#[cfg(windows)]
fn retention_import_in_sibling(
    app: &mut App,
    folder: PathBuf,
    before_apply: impl FnOnce(&mut App),
) -> ViewerContextId {
    let items = app.items.clone();
    let sibling = app.build_window_context_for_test(1227, |mounted| {
        mounted.current_folder = Some(folder.clone());
        mounted.items = items;
        mounted.fullscreen_idx = None;
        mounted.visible_indices = (0..6).collect();
        mounted.details_order = mounted.visible_indices.clone();
        mounted.image_metas = vec![Some((1, 5)); 6];
        mounted.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; 6];
    });
    let (result_tx, result) = app
        .with_viewer_context(sibling, |mounted| {
            let (tx, _rx) = mpsc::channel::<ThumbMsg>();
            let now = std::time::Instant::now();
            let mut state = SidecarRestoreState {
                checking_relay: None,
                common: Common {
                    modal_observation: SidecarModalObservation::default(),
                    request_id: 1,
                    started_at: now,
                    target_context: mounted.projected_viewer_context_id(),
                    items_generation: mounted.items_generation,
                    folder: folder.clone(),
                    data_dir: crate::data_dir::get(),
                    families: crate::sidecar_import::ImportFamilies {
                        edits: true,
                        tags: false,
                    },
                    tag_item_keys: Vec::new(),
                    source_path: Some(folder.clone()),
                    continuation: ContinuationOwner::Live(SidecarLoadContinuation {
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
                        items_len: 6,
                        detached_physical: false,
                        tx,
                        cancel: Arc::new(AtomicBool::new(false)),
                        restore_started_at: now,
                        restore_intent: crate::app::StartupListIntent::PreservePresentation,
                    }),
                    deferred_fullscreen: None,
                    favorite_failures: Vec::new(),
                    warning: None,
                    source_change_reprobe: false,
                    book_restore: None,
                    clear_sidecar_cache_after_flush: false,
                    effects: RestoreEffects::default(),
                },
                phase: Phase::Resuming,
            };
            let phase = mounted
                .sidecar_restore_start_running(&mut state, RequiredAction::Import { edits: true });
            let Phase::Running(running) = phase else {
                panic!("real import must start")
            };
            let result = running
                .rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            let (result_tx, rx) = mpsc::channel();
            state.phase = Phase::Running(Running { rx });
            mounted.sidecar_restore = Some(Box::new(state));
            (result_tx, result)
        })
        .unwrap();
    before_apply(app);
    result_tx
        .send(result)
        .unwrap_or_else(|_| panic!("restore result receiver dropped"));
    app.with_viewer_context(sibling, |mounted| {
        let ctx = egui::Context::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while mounted.sidecar_restore.is_some() {
            assert!(
                std::time::Instant::now() < deadline,
                "sibling import stalled"
            );
            mounted.poll_sidecar_restore(&ctx);
            std::thread::yield_now();
        }
    })
    .unwrap();
    sibling
}

#[cfg(windows)]
#[test]
fn edit_preview_retention_close_during_import_still_saves_pages_it_does_not_touch() {
    // An import names pages directly in its folder. A viewer closing while it runs must keep
    // saving every other page: a sibling in the same folder, or one in a child folder.
    for import_parent_folder in [false, true] {
        let mut env = retention_spread_fixture();
        let app = &mut env.app;
        app.spread_mode = crate::settings::SpreadMode::Single;
        let own_folder = app.current_folder.clone().unwrap();
        let folder = if import_parent_folder {
            own_folder.parent().unwrap().to_path_buf()
        } else {
            own_folder
        };
        let key = app.page_path_key(0).unwrap();
        app.mask_pages.insert(0);
        app.mask_page_keys.insert(key.clone());
        let mut sidecar = crate::sidecar::SidecarFile::new(folder.clone());
        sidecar.set_export_crop(
            "1.png",
            crate::export_crop::CropSettings {
                rect: crate::export_crop::CropRect {
                    min_x: 1.0,
                    min_y: 1.0,
                    max_x: 3.0,
                    max_y: 5.0,
                },
                aspect_mode: crate::export_crop::CropAspectMode::Free,
                source_size: Some([4, 6]),
            },
        );
        assert!(sidecar.flush_blocking());
        let imported = crate::adjustment_db::normalize_path(&folder.join("1.png"));
        assert!(!retention_preview_exists(app, &key));
        retention_import_in_sibling(app, folder, |app| {
            assert!(matches!(
                &app.sidecar_restore.as_ref().unwrap().phase,
                Phase::Running(_)
            ));
            assert!(
                app.export_crop_db
                    .as_ref()
                    .unwrap()
                    .get(&imported)
                    .is_some(),
                "the import must really have committed an edit"
            );
            app.close_fullscreen();
            assert!(app.fullscreen_idx.is_none());
            assert!(
                retention_preview_exists(app, &key),
                "an untouched page must be saved: import_parent_folder={import_parent_folder}"
            );
        });
        assert!(
            retention_preview_exists(app, &key),
            "applying the import must keep it: import_parent_folder={import_parent_folder}"
        );
    }
}

#[cfg(windows)]
#[test]
fn edit_preview_retention_imported_unloaded_comic_never_saves_annotationless_preview() {
    let mut env = retention_spread_fixture();
    let app = &mut env.app;
    let key = app.page_path_key(0).unwrap();
    app.mask_pages.insert(0);
    app.mask_page_keys.insert(app.page_path_key(0).unwrap());
    app.comic_docs.insert(key.clone(), Vec::new());
    app.cache_current_edit_preview_if_ready();
    assert!(retention_preview_exists(app, &key));
    let objects = vec![comic_core::AnnotationObject::new_bubble(
        1,
        (2.0, 3.0),
        comic_core::BubbleObject::default(),
    )];
    let folder = app.current_folder.clone().unwrap();
    let mut sidecar = crate::sidecar::SidecarFile::new(folder.clone());
    sidecar.set_comic("0.png", objects.clone());
    sidecar.set_export_crop(
        "1.png",
        crate::export_crop::CropSettings {
            rect: crate::export_crop::CropRect {
                min_x: 1.0,
                min_y: 1.0,
                max_x: 3.0,
                max_y: 5.0,
            },
            aspect_mode: crate::export_crop::CropAspectMode::Free,
            source_size: Some([4, 6]),
        },
    );
    assert!(sidecar.flush_blocking());
    retention_import_crop_in_sibling(app, folder);
    assert_eq!(app.comic_db.as_ref().unwrap().get(&key), Some(objects));
    assert!(app.comic_page_keys.contains(&key));
    assert!(
        !app.comic_docs.contains_key(&key),
        "import clears the old shared document cache"
    );
    assert!(app.mask_pages.contains(&0));
    assert!(
        app.edit_result_cache
            .contains_key(&app.current_edit_result_key(0))
    );
    assert!(!retention_preview_exists(app, &key));
    while app.edit_preview_cache.as_ref().unwrap().try_recv().is_ok() {}
    app.close_fullscreen();
    assert!(
        !retention_preview_exists(app, &key),
        "close must not save the resident result without imported annotations"
    );
    while let Ok(event) = app.edit_preview_cache.as_ref().unwrap().try_recv() {
        assert!(
            !matches!(event, crate::edit_preview_cache::EditPreviewEvent::Saved { item_key } if item_key == key)
        );
    }
}

#[test]
fn edit_preview_retention_explicit_empty_comic_document_can_save_other_edits() {
    let mut env = retention_spread_fixture();
    let app = &mut env.app;
    let key = app.page_path_key(0).unwrap();
    app.mask_pages.insert(0);
    app.mask_page_keys.insert(app.page_path_key(0).unwrap());
    app.save_comic_objects(0, &key, &[]);
    assert_eq!(app.comic_docs.get(&key), Some(&Vec::new()));
    // The shared rollup may still advertise the former annotation; a loaded
    // empty document represents an intentional deletion, not an unloaded scene.
    app.comic_page_keys.insert(key.clone());
    assert!(matches!(
        app.snapshot_edit_preview_close_update(0),
        Some(crate::app::EditPreviewCloseUpdate::Save {
            annotations: None,
            ..
        })
    ));
    app.close_fullscreen();
    assert!(retention_preview_exists(app, &key));
}

#[cfg(windows)]
#[test]
fn edit_preview_retention_stale_sibling_crop_never_resurrects_on_close_or_page_change() {
    use crate::export_crop::{CropAspectMode, CropRect, CropSettings};
    for page_change in [false, true] {
        for anchor in [0, 1] {
            let mut env = retention_spread_fixture();
            let app = &mut env.app;
            app.fullscreen_idx = Some(anchor);
            assert_eq!(
                app.spread_display_composition_for_anchor(anchor)
                    .navigation_pages(),
                &[0, 1]
            );
            let keys = [app.page_path_key(0).unwrap(), app.page_path_key(1).unwrap()];
            for idx in [0, 1] {
                app.mask_db
                    .as_ref()
                    .unwrap()
                    .set(&keys[idx], &[true; 24], &[], 4, 6)
                    .unwrap();
                app.mask_page_keys.insert(keys[idx].clone());
                app.mask_pages.insert(idx);
                app.edit_result_cache.insert(
                    app.current_edit_result_key(idx),
                    crate::app::EditResultEntry::raster(
                        Arc::new(egui::ColorImage::filled([4, 6], egui::Color32::RED)),
                        None,
                    ),
                );
            }
            app.cache_current_edit_preview_if_ready();
            assert!(retention_preview_exists(app, &keys[0]));
            assert!(retention_preview_exists(app, &keys[1]));
            let folder = app.current_folder.clone().unwrap();
            let crop = CropSettings {
                rect: CropRect {
                    min_x: 1.0,
                    min_y: 1.0,
                    max_x: 3.0,
                    max_y: 5.0,
                },
                aspect_mode: CropAspectMode::Free,
                source_size: Some([4, 6]),
            };
            let mut sidecar = crate::sidecar::SidecarFile::new(folder.clone());
            sidecar.set_export_crop("1.png", crop);
            assert!(sidecar.flush_blocking());
            retention_import_crop_in_sibling(app, folder.clone());
            assert_eq!(app.fullscreen_idx, Some(anchor));
            assert_eq!(
                app.export_crop_db.as_ref().unwrap().get(&keys[1]),
                Some(crop)
            );
            assert!(app.export_crop_page_keys.contains(&keys[1]));
            assert!(!app.export_crop_pages.contains(&1));
            assert!(!app.export_crop_page_settings.contains_key(&1));
            for idx in [0, 1] {
                assert!(app.mask_pages.contains(&idx));
                assert!(
                    app.edit_result_cache
                        .contains_key(&app.current_edit_result_key(idx))
                );
            }
            assert!(
                !retention_preview_exists(app, &keys[1]),
                "import must delete old preview"
            );
            retention_wait_preview_idle(app);
            while app.edit_preview_cache.as_ref().unwrap().try_recv().is_ok() {}
            if page_change {
                app.open_fullscreen(2, crate::app::HistoryTrigger::UserChosen);
                assert_eq!(app.fullscreen_idx, Some(2));
            } else {
                app.close_fullscreen();
                assert!(app.fullscreen_idx.is_none());
            }
            assert!(retention_preview_exists(app, &keys[0]));
            assert!(
                !retention_preview_exists(app, &keys[1]),
                "stale context resurrected imported page: anchor={anchor} page_change={page_change}"
            );
            let mut saved_zero = false;
            while let Ok(event) = app.edit_preview_cache.as_ref().unwrap().try_recv() {
                if let crate::edit_preview_cache::EditPreviewEvent::Saved { item_key } = event {
                    assert_ne!(item_key, keys[1], "stale page must never enqueue Save");
                    saved_zero |= item_key == keys[0];
                }
            }
            assert!(saved_zero, "the unchanged partner must still enqueue Save");
        }
    }
}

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

pub(super) fn retention_spread_fixture() -> crate::app::tests::phase_c_support::AppTestEnv {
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
                preview: None,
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
    app.mask_page_keys.insert(app.page_path_key(1).unwrap());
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

fn retention_prepare_preview_pair(app: &mut App, use_layout: bool) {
    use crate::displayed_image_transform::{
        DisplayedImageTransform, DisplayedImageTransformInput, FullscreenFitScaleLimits,
        FullscreenPageLayoutKind, RectPixelFit, ResolvedDisplayPlacement,
    };
    use crate::fullscreen_specified_scale::FullscreenFitInput;
    app.fullscreen_page_layout.clear();
    if use_layout {
        app.fullscreen_page_layout
            .begin(FullscreenPageLayoutKind::Spread);
        for page_idx in [0, 1] {
            let transform = DisplayedImageTransform::resolve(DisplayedImageTransformInput {
                page_idx,
                viewport_rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(40.0, 60.0)),
                source_size: egui::vec2(4.0, 6.0),
                texture_size: egui::vec2(4.0, 6.0),
                rotation: crate::rotation_db::Rotation::None,
                mirror_x: false,
                free_rotation_rad: 0.0,
                content_bbox: None,
                fit_mode: FullscreenFitInput::legacy(crate::settings::FullscreenFitMode::Page),
                fit_scale_limits: FullscreenFitScaleLimits::default(),
                pixels_per_point: 1.0,
                placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
                pixel_fit: RectPixelFit::Texels,
            })
            .unwrap();
            app.fullscreen_page_layout.push(transform);
        }
        // Remove installed topology so only the displayed layout proves the pair.
        app.viewer_navigation_caches.invalidate();
        assert_eq!(app.fullscreen_page_layout.spread_pair(), Some((0, 1)));
        assert!(app.peek_spread_display_composition_for_anchor(0).is_none());
    } else {
        assert!(app.fullscreen_page_layout.spread_pair().is_none());
        assert_eq!(
            app.peek_spread_display_composition_for_anchor(0)
                .unwrap()
                .navigation_pages(),
            &[0, 1],
            "the installed read-only composition must prove the partner"
        );
    }
    assert_eq!(app.edit_preview_page_indices(None), vec![0, 1]);
}

#[test]
fn edit_preview_retention_g1_close_saves_edited_spread_partner() {
    for use_layout in [true, false] {
        let mut app = retention_spread_fixture();
        let key = retention_seed_partner_edit(&mut app);
        retention_prepare_preview_pair(&mut app, use_layout);
        app.close_fullscreen();
        assert!(app.fullscreen_idx.is_none(), "close must complete");
        assert!(
            retention_preview_exists(&app, &key),
            "編集プレビューが無い: close saved only anchor 0, omitting edited partner 1"
        );
    }
}

#[test]
fn edit_preview_retention_g2_page_change_saves_edited_spread_partner() {
    for use_layout in [true, false] {
        let mut app = retention_spread_fixture();
        let key = retention_seed_partner_edit(&mut app);
        retention_prepare_preview_pair(&mut app, use_layout);
        app.open_fullscreen(2, crate::app::HistoryTrigger::UserChosen);
        assert_eq!(app.fullscreen_idx, Some(2), "page change must complete");
        assert!(
            retention_preview_exists(&app, &key),
            "編集プレビューが無い: page change saved only anchor 0, omitting edited partner 1"
        );
    }
}

#[test]
fn edit_preview_retention_legacy_crop_with_canonical_dimensions_matches_export_without_adoption() {
    use crate::export_crop::{CropAspectMode, CropRect, CropSettings};
    for max in [[3.0, 5.0], [12.0, 18.0]] {
        let mut env = retention_spread_fixture();
        let app = &mut env.app;
        let key = app.page_path_key(0).unwrap();
        let settings = CropSettings {
            rect: CropRect {
                min_x: 1.0,
                min_y: 1.0,
                max_x: max[0],
                max_y: max[1],
            },
            aspect_mode: CropAspectMode::Free,
            source_size: None,
        };
        app.export_crop_page_settings.insert(0, settings);
        app.export_crop_pages.insert(0);
        app.export_crop_page_keys
            .insert(app.page_path_key(0).unwrap());
        let db_before = app.export_crop_db.as_ref().unwrap().get(&key);
        app.edit_result_cache.insert(
            app.current_edit_result_key(0),
            crate::app::EditResultEntry::raster(
                Arc::new(egui::ColorImage::filled([8, 12], egui::Color32::RED)),
                None,
            ),
        );
        assert_eq!(
            app.canonical_source_dimensions(0).unwrap().as_size(),
            [4, 6]
        );
        let Some(crate::app::EditPreviewCloseUpdate::Save { crop, .. }) =
            app.snapshot_edit_preview_close_update(0)
        else {
            panic!("resident edited page must be saveable")
        };
        assert_eq!(app.export_crop_page_settings.get(&0), Some(&settings));
        assert_eq!(app.export_crop_db.as_ref().unwrap().get(&key), db_before);
        // Invoke the old, mutating export path only after proving snapshot did not adopt.
        assert_eq!(crop, app.export_crop_rect_for_pixels(0, [8, 12]));
    }
}

#[test]
fn edit_preview_retention_legacy_crop_with_unknown_dimensions_stays_unbaked() {
    use crate::export_crop::{CropAspectMode, CropRect, CropSettings};
    let mut env = retention_spread_fixture();
    let app = &mut env.app;
    let settings = CropSettings {
        rect: CropRect {
            min_x: 1.0,
            min_y: 1.0,
            max_x: 3.0,
            max_y: 5.0,
        },
        aspect_mode: CropAspectMode::Free,
        source_size: None,
    };
    app.export_crop_page_settings.insert(0, settings);
    app.export_crop_pages.insert(0);
    app.export_crop_page_keys
        .insert(app.page_path_key(0).unwrap());
    // Only the edited result is resident; early raster dimensions are not a crop basis here.
    app.fs_cache.remove(&0);
    app.fs_early_dims.insert(0, [4, 6]);
    assert!(app.canonical_source_dimensions(0).is_none());
    assert!(app.resident_export_crop_source_size(0).is_some());
    let Some(crate::app::EditPreviewCloseUpdate::Save { crop, .. }) =
        app.snapshot_edit_preview_close_update(0)
    else {
        panic!("resident edited page must be saveable")
    };
    assert_eq!(crop, None);
    assert_eq!(app.export_crop_page_settings.get(&0), Some(&settings));
    assert_eq!(app.export_crop_rect_for_pixels(0, [4, 6]), None);
}

#[test]
fn edit_preview_retention_unknown_spread_uses_current_without_preparing_topology() {
    let mut env = retention_spread_fixture();
    let app = &mut env.app;
    app.fullscreen_page_layout.clear();
    app.viewer_navigation_caches.invalidate();
    app.rotation_cache.clear();
    assert!(app.peek_spread_display_composition_for_anchor(0).is_none());
    assert_eq!(app.edit_preview_page_indices(None), vec![0]);
    assert!(
        app.rotation_cache.is_empty(),
        "read-only selection must not hydrate rotations"
    );
    assert!(app.peek_spread_display_composition_for_anchor(0).is_none());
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

#[test]
fn edit_preview_retention_g4_close_collapsed_tool_saves_both_pages() {
    let mut env = retention_spread_fixture();
    let app = &mut env.app;
    let partner_key = retention_seed_partner_edit(app);
    app.mask_pages.insert(0);
    app.mask_page_keys.insert(app.page_path_key(0).unwrap());
    let anchor_key = app.page_path_key(0).unwrap();
    app.enter_text_mode(0);
    assert!(app.text_mode);
    assert_eq!(app.text_spread_ctx.unwrap().pair, (0, 1));
    assert_eq!(app.spread_mode, crate::settings::SpreadMode::Single);
    assert_eq!(app.edit_preview_page_indices(None), vec![0, 1]);
    app.close_fullscreen();
    assert!(app.fullscreen_idx.is_none());
    assert!(retention_preview_exists(app, &anchor_key));
    assert!(retention_preview_exists(app, &partner_key));
}

#[cfg(windows)]
#[test]
fn edit_preview_retention_g5_temporary_context_uses_only_its_own_pivots() {
    let mut env = retention_spread_fixture();
    let app = &mut env.app;
    let sibling_items = app.items.clone();
    let sibling = app.build_window_context_for_test(1219, |mounted| {
        mounted.items = sibling_items;
        mounted.fullscreen_idx = Some(4);
        mounted.spread_mode = crate::settings::SpreadMode::Single;
        mounted.visible_indices = (0..6).collect();
        mounted.image_metas = vec![Some((1, 5)); 6];
        for idx in 0..6 {
            mounted.mask_pages.insert(idx);
            mounted
                .mask_page_keys
                .insert(mounted.page_path_key(idx).unwrap());
            mounted.edit_result_cache.insert(
                mounted.current_edit_result_key(idx),
                crate::app::EditResultEntry::raster(
                    Arc::new(egui::ColorImage::filled([4, 6], egui::Color32::GREEN)),
                    None,
                ),
            );
        }
    });
    let foreground = crate::app::PageEditSpreadPivot {
        saved_mode: crate::settings::SpreadMode::Ltr,
        pair: (4, 5),
        navigation_anchor_idx: 4,
    };
    app.text_spread_ctx = Some(foreground);
    // A leftover foreground pivot must not select slots from a different page.
    assert_eq!(app.edit_preview_page_indices(None), vec![0, 1]);
    app.fullscreen_idx = None;
    assert!(app.edit_preview_page_indices(Some(foreground)).is_empty());
    app.fullscreen_idx = Some(0);
    app.erase_spread_ctx = Some(foreground);
    app.text_spread_ctx = Some(crate::app::PageEditSpreadPivot {
        pair: (2, 3),
        navigation_anchor_idx: 2,
        ..foreground
    });
    app.fullscreen_idx = Some(2);
    app.spread_mode = crate::settings::SpreadMode::Single;
    assert_eq!(app.edit_preview_page_indices(None), vec![2, 3]);
    app.erase_spread_ctx = None;
    app.text_spread_ctx = Some(foreground);
    app.fullscreen_idx = Some(0);
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    let forbidden_key = app.page_path_key(5).unwrap();
    app.with_viewer_context(sibling, |mounted| {
        assert!(!mounted.page_edit_tools_owned_by_projected_context());
        assert_eq!(mounted.fullscreen_idx, Some(4));
        assert_eq!(mounted.edit_preview_page_indices(None), vec![4]);
        mounted.local_adjust_spread_ctx =
            mounted.capture_local_page_edit_pivot(crate::app::PageEditSpreadPivot {
                saved_mode: crate::settings::SpreadMode::Ltr,
                pair: (2, 3),
                navigation_anchor_idx: 2,
            });
        assert_eq!(mounted.edit_preview_page_indices(None), vec![4]);
        assert_eq!(mounted.edit_preview_page_indices(Some(foreground)), vec![4]);
        // Current 4 overlaps the foreign pair (4,5): an owner bug would save 5.
        mounted.cache_current_edit_preview_if_ready();
        assert!(retention_preview_exists(
            mounted,
            &mounted.page_path_key(4).unwrap()
        ));
        assert!(!retention_preview_exists(mounted, &forbidden_key));
        mounted.fullscreen_idx = Some(0);
        mounted.spread_mode = crate::settings::SpreadMode::Ltr;
        mounted.spread_display_composition_for_anchor(0);
        assert_eq!(mounted.edit_preview_page_indices(None), vec![0, 1]);
        mounted.spread_mode = crate::settings::SpreadMode::Single;
        mounted.fullscreen_idx = None;
        assert!(mounted.edit_preview_page_indices(None).is_empty());
        mounted.fullscreen_idx = Some(2);
        // Ignore the departing foreign pair, then accept the context's own pair.
        assert_eq!(
            mounted.edit_preview_page_indices(Some(foreground)),
            vec![2, 3]
        );
        mounted.cache_current_edit_preview_if_ready();
        for idx in [2, 3] {
            assert!(retention_preview_exists(
                mounted,
                &mounted.page_path_key(idx).unwrap()
            ));
        }
        assert!(!retention_preview_exists(
            mounted,
            &mounted.page_path_key(0).unwrap()
        ));
    })
    .unwrap();
    assert_eq!(app.text_spread_ctx.unwrap().pair, foreground.pair);
    assert!(
        !retention_preview_exists(app, &forbidden_key),
        "foreground indices leaked into sibling save"
    );
}

#[test]
fn edit_preview_retention_g6_fold_retires_pending_page_result_before_completed_partner_save() {
    let mut env = retention_spread_fixture();
    let app = &mut env.app;
    app.fullscreen_idx = Some(1);
    app.spread_mode = crate::settings::SpreadMode::Single;
    let mut mask = local_adjust_core::RasterVectorMask::empty(4, 6);
    mask.shapes.push(local_adjust_core::MaskShape::Ellipse {
        op: local_adjust_core::ShapeOp::Add,
        center: [0.5, 0.5],
        rx: 0.125,
        ry: 0.125,
        rotation_rad: 0.0,
    });
    app.set_local_adjust_layers_for_idx_memory_only(
        1,
        local_adjust_core::LocalAdjustmentLayers::new(vec![
            local_adjust_core::LocalAdjustmentLayer::new(
                "layer",
                local_adjust_core::LocalMask::RasterVector(mask),
                local_adjust_core::LocalEffect::None,
            ),
        ]),
    );
    // The memory-only setter is for a page whose saved layers already registered this key.
    app.local_adjust_page_keys
        .insert(app.page_path_key(1).unwrap());
    app.local_adjust_mode = true;
    app.local_adjust_selected_shape = Some(0);
    app.local_adjust_mask_edit_target = crate::app::LocalAdjustMaskEditTarget::Base;
    app.select_local_page_edit_layer(1, 0);
    assert!(app.nudge_selected_local_adjust_shape_from_shortcut(1, 0.125, 0.0));
    assert!(app.local_adjust_shape_key_edit.is_some());
    let key = app.page_path_key(1).unwrap();
    // Folding retires every render generation of the pending page. A completed
    // edited partner stays resident and must actually enqueue Save after fold.
    app.local_adjust_spread_ctx =
        app.capture_local_page_edit_pivot(crate::app::PageEditSpreadPivot {
            saved_mode: crate::settings::SpreadMode::Ltr,
            pair: (0, 1),
            navigation_anchor_idx: 0,
        });
    app.mask_pages.insert(0);
    app.mask_page_keys.insert(app.page_path_key(0).unwrap());
    let partner_key = app.page_path_key(0).unwrap();
    app.edit_result_cache.insert(
        app.current_edit_result_key(0),
        crate::app::EditResultEntry::raster(
            Arc::new(egui::ColorImage::filled([4, 6], egui::Color32::GREEN)),
            None,
        ),
    );
    // The pending page's own resident result is retired by fold; only the completed
    // partner may Save. A Save for this page cannot count as partner success.
    app.edit_result_cache.insert(
        app.current_edit_result_key(1),
        crate::app::EditResultEntry::raster(
            Arc::new(egui::ColorImage::filled([4, 6], egui::Color32::RED)),
            None,
        ),
    );
    assert!(matches!(
        app.snapshot_edit_preview_close_update(1),
        Some(crate::app::EditPreviewCloseUpdate::Save { .. })
    ));
    retention_wait_preview_idle(app);
    while app.edit_preview_cache.as_ref().unwrap().try_recv().is_ok() {}
    app.exit_local_adjust_mode(
        crate::app::page_edit_item_change::LocalAdjustmentExitPreview::CacheCurrent,
    );
    assert!(app.local_adjust_shape_key_edit.is_none());
    assert!(!app.local_adjust_mode);
    app.finish_local_adjust_writes();
    retention_wait_preview_idle(app);
    let mut saved = false;
    let mut invalidated = false;
    while let Ok(event) = app.edit_preview_cache.as_ref().unwrap().try_recv() {
        match event {
            crate::edit_preview_cache::EditPreviewEvent::Saved { item_key }
                if item_key == partner_key =>
            {
                assert!(invalidated, "pending fold must happen before Save");
                saved = true;
            }
            crate::edit_preview_cache::EditPreviewEvent::Saved { item_key } if item_key == key => {
                panic!("fold must retire the pending page's resident result")
            }
            crate::edit_preview_cache::EditPreviewEvent::Invalidated { item_key }
                if item_key == partner_key =>
            {
                assert!(
                    !saved,
                    "completed partner must never be invalidated after Save"
                );
            }
            crate::edit_preview_cache::EditPreviewEvent::Invalidated { item_key }
                if item_key == key =>
            {
                assert!(!saved, "fold Delete must never follow Save");
                invalidated = true;
            }
            _ => {}
        }
    }
    assert!(
        invalidated,
        "real pending edit must invalidate the old preview"
    );
    assert!(saved, "completed partner must enqueue Save after fold");
    assert!(retention_preview_exists(app, &partner_key));
}

#[test]
fn edit_preview_retention_h_unedited_or_nonresident_partner_keeps_shared_preview() {
    for nonresident in [false, true] {
        let mut env = retention_spread_fixture();
        let app = &mut env.app;
        let key = retention_seed_partner_edit(app);
        app.cache_current_edit_preview_if_ready();
        assert!(retention_preview_exists(app, &key));
        let load_pixels = |app: &App| {
            app.edit_preview_cache
                .as_ref()
                .unwrap()
                .db()
                .load(&key, 1, 5, 8)
                .unwrap()
                .image
                .pixels()
                .to_vec()
        };
        let before = load_pixels(app);
        while app.edit_preview_cache.as_ref().unwrap().try_recv().is_ok() {}
        if nonresident {
            app.edit_result_cache
                .remove(&app.current_edit_result_key(1));
        } else {
            app.mask_pages.remove(&1);
            app.edit_result_cache.insert(
                app.current_edit_result_key(1),
                crate::app::EditResultEntry::raster(
                    Arc::new(egui::ColorImage::filled([4, 6], egui::Color32::BLUE)),
                    None,
                ),
            );
        }
        assert!(matches!(
            app.snapshot_edit_preview_close_update(1),
            Some(crate::app::EditPreviewCloseUpdate::Skip { .. })
        ));
        app.close_fullscreen();
        assert!(retention_preview_exists(app, &key));
        assert_eq!(
            load_pixels(app),
            before,
            "Skip must neither save nor delete the shared preview"
        );
        while let Ok(event) = app.edit_preview_cache.as_ref().unwrap().try_recv() {
            assert!(
                !matches!(event,
                crate::edit_preview_cache::EditPreviewEvent::Saved { item_key } if item_key == key),
                "a skipped partner must not enqueue Save"
            );
        }
    }
}

#[test]
fn edit_preview_1334_migrated_zip_hydration_can_save_all_families() {
    edit_preview_1334_migrated_zip_adoption(false);
}

#[test]
fn edit_preview_1334_migrated_zip_worker_projection_can_save_all_families() {
    edit_preview_1334_migrated_zip_adoption(true);
}

fn edit_preview_1334_migrated_zip_adoption(worker_projection: bool) {
    for family in [
        RetentionEditFamily::LocalAdjust,
        RetentionEditFamily::Mask,
        RetentionEditFamily::Conceal,
        RetentionEditFamily::Crop,
    ] {
        let mut env = retention_spread_fixture();
        let data_dir = env.tmp.path().to_path_buf();
        let app = &mut env.app;
        let zip = data_dir.join("legacy.zip");
        let old_name = "\u{f4}\u{b7}\u{fb}{\u{ee}\u{3a9}.png";
        let new_name = "\u{65e5}\u{672c}\u{8a9e}.png";
        let old = crate::adjustment_db::zip_entry_key(&zip, old_name);
        let new = crate::adjustment_db::zip_entry_key(&zip, new_name);
        match family {
            RetentionEditFamily::LocalAdjust => app
                .local_adjust_db
                .as_ref()
                .unwrap()
                .set_layers(
                    &old,
                    &[local_adjust_core::LocalAdjustmentLayer::new(
                        "layer",
                        local_adjust_core::LocalMask::Full,
                        local_adjust_core::LocalEffect::None,
                    )],
                )
                .unwrap(),
            RetentionEditFamily::Mask => app
                .mask_db
                .as_ref()
                .unwrap()
                .set(&old, &[true; 24], &[], 4, 6)
                .unwrap(),
            RetentionEditFamily::Conceal => app
                .conceal_db
                .as_ref()
                .unwrap()
                .set(&old, &[true; 24], &[], 4, 6)
                .unwrap(),
            RetentionEditFamily::Crop => app
                .export_crop_db
                .as_ref()
                .unwrap()
                .set(
                    &old,
                    crate::export_crop::CropSettings {
                        rect: crate::export_crop::CropRect {
                            min_x: 1.0,
                            min_y: 1.0,
                            max_x: 3.0,
                            max_y: 5.0,
                        },
                        aspect_mode: crate::export_crop::CropAspectMode::Free,
                        source_size: Some([4, 6]),
                    },
                )
                .unwrap(),
        }
        family.set_global(app, &old, true);
        let objects = vec![comic_core::AnnotationObject::new_text(
            1,
            (0.0, 0.0),
            comic_core::TextBlock::default(),
        )];
        app.comic_db.as_ref().unwrap().set(&old, &objects).unwrap();
        app.comic_page_keys.insert(old.clone());
        app.adjustment_db
            .as_ref()
            .unwrap()
            .set_page_params(&old, &crate::adjustment::AdjustParams::default())
            .unwrap();
        app.adjusted_page_keys.insert(old.clone());
        assert_eq!(
            crate::zip_key_migration::run_migration_at(
                &data_dir,
                &zip,
                &[(old_name.into(), new_name.into())]
            ),
            3
        );
        app.items[0] = GridItem::ZipImage {
            zip_path: zip.clone(),
            entry_name: new_name.into(),
        };
        if worker_projection {
            let prepared =
                crate::app::page_edit_snapshot::PageEditSnapshot::load_and_project_stable(
                    &app.items,
                    crate::app::page_edit_snapshot::PageEditAvailability::for_app(app),
                    &AtomicBool::new(false),
                )
                .unwrap()
                .unwrap();
            app.install_prepared_page_edits(prepared);
        } else {
            app.rehydrate_page_edit_state_for_current_items(&zip);
        }
        let global = match family {
            RetentionEditFamily::LocalAdjust => &app.local_adjust_page_keys,
            RetentionEditFamily::Mask => &app.mask_page_keys,
            RetentionEditFamily::Conceal => &app.conceal_page_keys,
            RetentionEditFamily::Crop => &app.export_crop_page_keys,
        };
        assert!(global.contains(&old), "adoption must only add keys");
        assert!(global.contains(&new), "migrated presence: {family:?}");
        assert!(app.comic_page_keys.contains(&new));
        assert!(app.adjusted_page_keys.contains(&new));
        app.comic_docs.insert(new.clone(), objects);
        app.edit_result_cache.insert(
            app.current_edit_result_key(0),
            crate::app::EditResultEntry::raster(
                Arc::new(egui::ColorImage::filled([4, 6], egui::Color32::WHITE)),
                None,
            ),
        );
        assert!(
            matches!(
                app.snapshot_edit_preview_close_update(0),
                Some(crate::app::EditPreviewCloseUpdate::Save { .. })
            ),
            "{family:?}"
        );
        // Another viewer deletes the shared presence while this one keeps its old projection.
        #[cfg(windows)]
        {
            let items = app.items.clone();
            let sibling = app.build_window_context_for_test(1334, |mounted| {
                mounted.items = items;
            });
            app.with_viewer_context(sibling, |mounted| family.set_global(mounted, &new, false))
                .unwrap();
        }
        #[cfg(not(windows))]
        family.set_global(app, &new, false);
        assert!(matches!(app.snapshot_edit_preview_close_update(0),
            Some(crate::app::EditPreviewCloseUpdate::Skip { observation })
            if observation.outcome == crate::app::EditPreviewCloseOutcome::SkipStaleContextEditingState));
    }
}

#[test]
fn edit_preview_1334_stale_worker_read_does_not_restore_deleted_presence() {
    let mut env = retention_spread_fixture();
    let app = &mut env.app;
    let key = app.page_path_key(0).unwrap();
    app.mask_db
        .as_ref()
        .unwrap()
        .set(&key, &[true; 24], &[], 4, 6)
        .unwrap();
    let prepared = crate::app::page_edit_snapshot::PageEditSnapshot::load_and_project_stable(
        &app.items,
        crate::app::page_edit_snapshot::PageEditAvailability::for_app(app),
        &AtomicBool::new(false),
    )
    .unwrap()
    .unwrap();
    app.delete_mask_with_sidecar(0);
    // The caller normally rejects this stamp; even direct adoption must not publish presence.
    app.install_prepared_page_edits(prepared);
    assert!(!app.mask_page_keys.contains(&key));
}

#[test]
fn edit_preview_1334_volatile_local_read_does_not_publish_draft_presence() {
    let mut env = retention_spread_fixture();
    let app = &mut env.app;
    let key = app.page_path_key(0).unwrap();
    let mut prepared = crate::app::page_edit_snapshot::PageEditSnapshot::load_and_project_stable(
        &app.items,
        crate::app::page_edit_snapshot::PageEditAvailability::for_app(app),
        &AtomicBool::new(false),
    )
    .unwrap()
    .unwrap();
    prepared.snapshot.local_adjust.insert(key.clone());
    prepared.snapshot.volatile_keys.insert(key.clone());
    prepared.projection = prepared.snapshot.project(&app.items);
    app.install_prepared_page_edits(prepared);
    assert!(app.local_adjust_pages.contains(&0));
    assert!(!app.local_adjust_page_keys.contains(&key));
}

#[test]
fn edit_preview_1334_pending_local_deletion_is_not_undone_by_db_presence() {
    for worker_projection in [false, true] {
        let mut env = retention_spread_fixture();
        let app = &mut env.app;
        let key = app.page_path_key(0).unwrap();
        app.local_adjust_db
            .as_ref()
            .unwrap()
            .set_layers(
                &key,
                &[local_adjust_core::LocalAdjustmentLayer::new(
                    "old",
                    local_adjust_core::LocalMask::Full,
                    local_adjust_core::LocalEffect::None,
                )],
            )
            .unwrap();
        let prepared = crate::app::page_edit_snapshot::PageEditSnapshot::load_and_project_stable(
            &app.items,
            crate::app::page_edit_snapshot::PageEditAvailability::for_app(app),
            &AtomicBool::new(false),
        )
        .unwrap()
        .unwrap();
        let target = app.page_adjustment_target_for_idx(0).unwrap();
        app.local_adjust_write_pending.insert(
            key.clone(),
            crate::app::LocalAdjustWritePending {
                generation: 1,
                origin: crate::app::LocalAdjustWriteOrigin {
                    context: app.projected_viewer_context_id(),
                    target,
                    revision: 1,
                },
                layers: Default::default(),
            },
        );
        if worker_projection {
            app.install_prepared_page_edits(prepared);
        } else {
            app.hydrate_local_adjust_layer_keys_for_current_items();
        }
        assert!(!app.local_adjust_page_keys.contains(&key));
    }
}

#[test]
fn edit_preview_1334_key_delta_does_not_restore_unread_deleted_presence() {
    let mut env = retention_spread_fixture();
    let app = &mut env.app;
    let prepared = crate::app::page_edit_snapshot::PageEditSnapshot::load_and_project_stable(
        &app.items,
        crate::app::page_edit_snapshot::PageEditAvailability::for_app(app),
        &AtomicBool::new(false),
    )
    .unwrap()
    .unwrap();
    // A streamed search list can retain a key outside its order after a sibling deletes it.
    let mut stale = crate::app::page_edit_snapshot::PageEditSnapshot::default();
    stale.mask.insert("c:/deleted-by-sibling.png".into());
    app.page_edit_snapshot = Some(Box::new(stale));
    app.apply_page_edit_key_delta(prepared, &[]);
    assert!(!app.mask_page_keys.contains("c:/deleted-by-sibling.png"));
}
