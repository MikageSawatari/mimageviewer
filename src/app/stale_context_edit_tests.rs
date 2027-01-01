use super::*;
use crate::app::tests::phase_c_support::{AppTestEnv, setup_app};
use crate::edit_bundle::{EditBundleDbPaths, PageEditBundle};
use local_adjust_core::{LocalAdjustmentLayer, LocalAdjustmentLayers, LocalEffect, LocalMask};

fn layers(name: &str) -> LocalAdjustmentLayers {
    LocalAdjustmentLayers::new(vec![LocalAdjustmentLayer::new(
        name,
        LocalMask::Full,
        LocalEffect::None,
    )])
}

fn fixture() -> (AppTestEnv, String) {
    let mut app = setup_app();
    let folder = app.tmp.path().join("pages");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("p.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([100, 110, 120, 255]))
        .save(&path)
        .unwrap();
    app.current_folder = Some(folder);
    app.items = vec![GridItem::Image(path)];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.image_metas = vec![None];
    app.visible_indices = vec![0];
    app.selected = Some(0);
    let key = app.page_path_key(0).unwrap();
    (app, key)
}

fn imported(
    app: &mut App,
    key: &str,
) -> (
    crate::export_crop::CropSettings,
    crate::adjustment::AdjustParams,
) {
    let crop = crate::export_crop::CropSettings {
        rect: crate::export_crop::CropRect {
            min_x: 0.0,
            min_y: 0.0,
            max_x: 1.0,
            max_y: 2.0,
        },
        aspect_mode: Default::default(),
        source_size: Some([2, 2]),
    };
    let mut adjust = crate::adjustment::AdjustParams::default();
    adjust.brightness = 17.0;
    app.local_adjust_db
        .as_ref()
        .unwrap()
        .set_layers(key, &layers("imported"))
        .unwrap();
    app.export_crop_db.as_ref().unwrap().set(key, crop).unwrap();
    app.adjustment_db
        .as_ref()
        .unwrap()
        .set_page_params(key, &adjust)
        .unwrap();
    let mut effects = RestoreEffects::default();
    effects.edits_changed = true;
    effects.edit_delta.local_adjusted.push(key.to_owned());
    effects.edit_delta.cropped.push(key.to_owned());
    effects.edit_delta.adjusted.push(key.to_owned());
    app.apply_sidecar_restore_global_effects(effects);
    (crop, adjust)
}

fn materialize(app: &mut App) {
    let request = EditMaterializeRequest {
        items_generation: app.items_generation,
        input_seq: app.input_seq,
        kind: EditMaterializeKind::Local {
            key: app.current_local_adjust_key(0),
            continuation: LocalMaterializeContinuation::Display,
        },
    };
    let result = run_local_materialize(
        request,
        Arc::new(egui::ColorImage::filled([2, 2], egui::Color32::WHITE)),
        LocalMaterializeLayers::Database {
            path: crate::local_adjust_db::LocalAdjustDb::db_path(),
            page_key: app.page_path_key(0).unwrap(),
        },
        Arc::new(AtomicBool::new(false)),
    );
    assert!(app.apply_edit_materialize_result(&egui::Context::default(), 0, result, request));
}

fn append_and_save(app: &mut App) {
    assert!(app.begin_local_page_edit(0));
    let doc = app.local_page_edit_layers_mut(0).unwrap();
    Arc::make_mut(doc).extend(layers("added").iter().cloned());
    app.project_local_page_edit_document(0);
    let target = app.page_adjustment_target_for_idx(0).unwrap();
    let doc = app.local_adjust_page_layers[&0].clone();
    app.set_local_adjust_layers_for_target(&target, doc);
    app.finish_local_adjust_writes();
}

#[cfg(windows)]
#[test]
fn stale_context_edit_1321_mode_change_rehydrates_folder_and_folder_snapshot() {
    for snapshot in [false, true] {
        let (mut app, key) = fixture();
        app.settings.detached_viewer_open_images_in_window = true;
        if snapshot {
            app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
            assert!(app.snapshot.is_some());
            assert!(app.page_edit_snapshot.is_none());
        }
        let selected = app.selected;
        app.grid_scroll.set_position(48.0);
        let scroll = app.grid_scroll.offset();
        let (crop, adjust) = imported(&mut app, &key);
        assert!(!app.local_adjust_page_layers.contains_key(&0));
        let mut candidate = (*app.settings).clone();
        candidate.detached_viewer_open_images_in_window = false;
        app.install_headless_preferences_state(candidate);
        app.apply_preferences_dialog(&egui::Context::default());
        assert!(!app.settings.detached_viewer_open_images_in_window);
        assert_eq!(app.selected, selected);
        assert_eq!(app.grid_scroll.offset(), scroll);
        assert_eq!(app.export_crop_page_settings[&0], crop);
        assert_eq!(app.adjustment_page_params[&0], adjust);
        materialize(&mut app);
        append_and_save(&mut app);
        assert_eq!(
            app.local_adjust_db
                .as_ref()
                .unwrap()
                .get_layers_checked(&key)
                .unwrap()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(app.export_crop_db.as_ref().unwrap().get(&key), Some(crop));
        assert_eq!(
            app.adjustment_db.as_ref().unwrap().get_page_params(&key),
            Some(adjust)
        );
    }
}

#[test]
fn stale_context_edit_1321_unloaded_document_blocks_until_materialized() {
    let (mut app, key) = fixture();
    imported(&mut app, &key);
    let before = app.local_adjust_db.as_ref().unwrap().get_layers_json(&key);
    assert!(!app.begin_local_page_edit(0));
    assert!(app.local_adjust_pages.contains(&0));
    assert_eq!(
        app.local_adjust_db.as_ref().unwrap().get_layers_json(&key),
        before
    );
    materialize(&mut app);
    append_and_save(&mut app);
    assert_eq!(app.local_adjust_page_layers[&0].len(), 2);
}

#[test]
fn stale_context_edit_1321_unreadable_row_survives_display_and_selected_reset() {
    let (mut app, key) = fixture();
    let (crop, adjust) = imported(&mut app, &key);
    let mut snapshot = page_edit_snapshot::PageEditSnapshot {
        order: Arc::new(page_edit_snapshot::PageKeyOrder::from_items(&app.items).unwrap()),
        ..Default::default()
    };
    snapshot.local_adjust.insert(key.clone());
    app.page_edit_snapshot = Some(Box::new(snapshot));
    let path = crate::local_adjust_db::LocalAdjustDb::db_path();
    rusqlite::Connection::open(path)
        .unwrap()
        .execute(
            "UPDATE local_adjust_pages SET layers_json = 'broken' WHERE page_path = ?1",
            [&key],
        )
        .unwrap();
    app.local_adjust_pages.insert(0);
    materialize(&mut app);
    assert!(app.local_adjust_page_keys.contains(&key));
    assert!(
        app.page_edit_snapshot
            .as_ref()
            .unwrap()
            .local_adjust
            .contains(&key)
    );
    assert!(!app.local_adjust_pages.contains(&0));
    let feedback_count = app.feedback_toasts_for_test.len();
    assert!(!app.begin_local_page_edit(0));
    assert!(!app.begin_local_page_edit(0));
    assert_eq!(app.feedback_toasts_for_test.len(), feedback_count + 2);

    assert_eq!(
        app.local_adjust_db
            .as_ref()
            .unwrap()
            .get_layers_json(&key)
            .as_deref(),
        Some("broken")
    );
    app.local_adjust_pages.insert(0);
    assert!(!app.load_local_adjust_layers_for_book_snapshot_sync(0));
    assert!(app.local_adjust_page_keys.contains(&key));
    let paths = EditBundleDbPaths::default_data_dir();
    let prepared =
        crate::edit_bundle_bulk::stale_context_edit_1321_reset_local_for_test(&paths, &key);
    app.commit_page_edit_bundle_to_runtime(Some(0), &key, None, prepared);
    assert!(!app.local_adjust_page_keys.contains(&key));
    assert!(!app.local_adjust_load_states.contains_key(&key));
    assert!(app.begin_local_page_edit(0));
    assert_eq!(app.export_crop_page_settings[&0], crop);
    assert_eq!(app.adjustment_page_params[&0], adjust);
    assert!(
        app.local_adjust_db
            .as_ref()
            .unwrap()
            .get_layers_checked(&key)
            .unwrap()
            .is_none()
    );
}

#[test]
fn stale_context_edit_1321_empty_loaded_deleted_and_missing_row_controls() {
    let (mut app, key) = fixture();
    assert!(app.begin_local_page_edit(0));
    app.set_local_adjust_layers_for_idx_memory_only(0, layers("loaded"));
    assert!(app.begin_local_page_edit(0));
    let target = app.page_adjustment_target_for_idx(0).unwrap();
    app.set_local_adjust_layers_for_target(&target, Default::default());
    assert!(app.begin_local_page_edit(0));
    app.finish_local_adjust_writes();
    app.local_adjust_page_keys.insert(key.clone());
    assert!(!app.begin_local_page_edit(0));
    materialize(&mut app);
    assert!(!app.local_adjust_page_keys.contains(&key));
    assert!(app.begin_local_page_edit(0));
}

#[cfg(windows)]
#[test]
fn stale_context_edit_1321_bundle_publishes_both_directions_and_reset_stays_reset() {
    let (mut app, key) = fixture();
    let items = app.items.clone();
    let sibling = app.build_window_context_for_test(1321, |owner| {
        owner.items = items;
        owner.page_edit_snapshot = Some(Box::new(page_edit_snapshot::PageEditSnapshot {
            order: Arc::new(page_edit_snapshot::PageKeyOrder::from_items(&owner.items).unwrap()),
            ..Default::default()
        }));
    });
    let (crop, adjust) = imported(&mut app, &key);
    let bundle = PageEditBundle {
        source_size: [2, 2],
        adjust: Some(adjust),
        export_crop: Some(crop),
        local_adjust_layers: Some(layers("paste")),
        ..Default::default()
    }
    .prepare()
    .unwrap();
    bundle
        .apply_atomic(&EditBundleDbPaths::default_data_dir(), &key)
        .unwrap();
    app.with_viewer_context(sibling, |owner| {
        owner.commit_page_edit_bundle_to_runtime(Some(0), &key, None, bundle)
    })
    .unwrap();
    assert_eq!(app.local_adjust_page_layers[&0][0].name, "paste");
    assert_eq!(app.export_crop_page_settings[&0], crop);
    let reset = PageEditBundle {
        source_size: [2, 2],
        ..Default::default()
    }
    .prepare()
    .unwrap();
    reset
        .apply_atomic(&EditBundleDbPaths::default_data_dir(), &key)
        .unwrap();
    app.commit_page_edit_bundle_to_runtime(Some(0), &key, None, reset);
    app.with_viewer_context(sibling, |owner| {
        assert!(!owner.local_adjust_pages.contains(&0));
        assert!(!owner.export_crop_pages.contains(&0));
        assert!(
            !owner
                .page_edit_snapshot
                .as_ref()
                .unwrap()
                .export_crop
                .contains_key(&key)
        );
        assert!(owner.begin_local_page_edit(0));
        assert!(owner.local_page_edit_layers_mut(0).unwrap().is_empty());
    })
    .unwrap();
    assert!(app.begin_local_page_edit(0));
    assert!(app.local_page_edit_layers_mut(0).unwrap().is_empty());
}

#[test]
fn stale_context_edit_1321_pending_and_live_document_survive_rehydrate() {
    let (mut app, key) = fixture();
    let target = app.page_adjustment_target_for_idx(0).unwrap();
    app.set_local_adjust_layers_for_target(&target, layers("pending"));
    assert!(app.local_adjust_write_pending.contains_key(&key));
    app.comic_docs.insert(key.clone(), Vec::new());
    app.rehydrate_main_after_viewer_mode_change();
    assert_eq!(app.local_adjust_page_layers[&0][0].name, "pending");
    assert!(app.comic_docs.contains_key(&key));
    app.finish_local_adjust_writes();
}

#[test]
fn stale_context_edit_1321_sql_failure_keeps_presence_without_rearming_display() {
    let (mut app, key) = fixture();
    imported(&mut app, &key);
    app.local_adjust_pages.insert(0);
    rusqlite::Connection::open(crate::local_adjust_db::LocalAdjustDb::db_path())
        .unwrap()
        .execute_batch("DROP TABLE local_adjust_pages")
        .unwrap();
    materialize(&mut app);
    assert!(app.local_adjust_page_keys.contains(&key));
    assert!(!app.local_adjust_pages.contains(&0));
    assert!(!app.begin_local_page_edit(0));
    assert!(!app.local_adjust_pages.contains(&0));
    app.maybe_start_local_adjust_render(0);
    assert!(app.local_adjust_pending.is_empty());
}

#[test]
fn stale_context_edit_1321_crop_and_adjustment_edits_preserve_other_imported_values() {
    let (mut app, key) = fixture();
    let (mut crop, mut adjust) = imported(&mut app, &key);
    app.rehydrate_main_after_viewer_mode_change();
    crop.rect.max_y = 1.0;
    app.set_export_crop_for_idx(0, Some(crop), [2, 2]);
    adjust.contrast = 12.0;
    app.set_page_params(0, adjust.clone());
    assert_eq!(
        app.local_adjust_db
            .as_ref()
            .unwrap()
            .get_layers_checked(&key)
            .unwrap()
            .unwrap()[0]
            .name,
        "imported"
    );
    assert_eq!(app.export_crop_db.as_ref().unwrap().get(&key), Some(crop));
    assert_eq!(
        app.adjustment_db.as_ref().unwrap().get_page_params(&key),
        Some(adjust)
    );
}

#[test]
fn stale_context_edit_1321_main_slider_defers_rehydrate() {
    let (mut app, key) = fixture();
    let (_, before) = imported(&mut app, &key);
    app.rehydrate_main_after_viewer_mode_change();
    let mut next = before.clone();
    next.brightness = 30.0;
    app.apply_adjustment_panel_edit_frame(
        0,
        AdjustScopeSelection::Page,
        before,
        next,
        true,
        true,
        false,
    );
    assert!(app.adjustment_drag_session.is_some());
    app.rehydrate_main_after_viewer_mode_change();
    assert!(app.rename_rehydrate_main_deferred);
    assert!(app.adjustment_drag_session.is_some());
}

#[test]
fn stale_context_edit_1321_exact_snapshot_without_folder_is_preserved() {
    let (mut app, _) = fixture();
    app.page_edit_snapshot = Some(Box::new(page_edit_snapshot::PageEditSnapshot {
        order: Arc::new(page_edit_snapshot::PageKeyOrder::from_items(&app.items).unwrap()),
        ..Default::default()
    }));
    app.current_folder = None;
    app.rehydrate_main_after_viewer_mode_change();
    assert!(app.page_edit_reconcile_pending.is_none());
}

#[test]
fn stale_context_edit_1321_loading_notice_is_repeated() {
    let (mut app, key) = fixture();
    imported(&mut app, &key);
    let before = app.feedback_toasts_for_test.len();
    assert!(!app.begin_local_page_edit(0));
    assert!(!app.begin_local_page_edit(0));
    assert_eq!(app.feedback_toasts_for_test.len(), before + 2);
    materialize(&mut app);
    assert!(app.begin_local_page_edit(0));
}

#[test]
fn stale_context_edit_1321_synthetic_grid_without_snapshot_is_untouched() {
    let (mut app, _) = fixture();
    app.current_folder = Some(smart_folder::smart_folder_synthetic_path(uuid::Uuid::nil()));
    assert!(app.page_edit_snapshot.is_none());
    app.rehydrate_main_after_viewer_mode_change();
    assert!(app.page_edit_reconcile_pending.is_none());
}

fn seed_rendered(app: &mut App, ctx: &egui::Context) {
    let pixels = Arc::new(egui::ColorImage::filled([2, 2], egui::Color32::WHITE));
    app.fs_cache.insert(
        0,
        FsCacheEntry::Static {
            preview: None,
            pdf_rerender_failures: Vec::new(),
            pdf_metadata: None,
            tex: ctx.load_texture("1321-source", pixels.clone(), egui::TextureOptions::LINEAR),
            pixels: pixels.clone(),
            source_dims: Some([2, 2]),
            load_seq: 0,
            animation: crate::fs_animation::StaticAnimationState::Still,
        },
    );
    app.local_adjust_cache.insert(
        app.current_local_adjust_key(0),
        LocalAdjustCacheEntry {
            texture_options: egui::TextureOptions::LINEAR,
            display_basis: normal_raster_material_basis([2, 2], [2, 2], None, false),
            pixels,
            texture: None,
        },
    );
}

#[test]
fn stale_context_edit_1321_rendered_without_document_loads_from_real_worker() {
    for raw_present in [false, true] {
        let (mut app, key) = fixture();
        imported(&mut app, &key);
        let ctx = egui::Context::default();
        seed_rendered(&mut app, &ctx);
        if !raw_present {
            app.fs_cache.remove(&0);
        }
        assert!(!app.begin_local_page_edit(0));
        app.maybe_start_local_adjust_render(0);
        assert!(
            app.current_local_adjust_pixels(0).is_some(),
            "retain old picture during read"
        );
        if !raw_present {
            assert!(
                app.fs_pending.contains_key(&0),
                "request the missing original despite retained picture"
            );
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while app.local_adjust_pending.is_empty() {
                app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
                app.maybe_start_local_adjust_render(0);
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }

        let pending = app
            .local_adjust_pending
            .remove(&0)
            .expect("Requested must bypass cache hit");
        let result = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        assert!(app.apply_edit_materialize_result(&ctx, 0, result, pending.request));
        assert!(!app.local_adjust_load_states.contains_key(&key));
        append_and_save(&mut app);
        assert_eq!(app.local_adjust_page_layers[&0][0].name, "imported");
        assert_eq!(app.local_adjust_page_layers[&0].len(), 2);
    }
}

#[test]
fn stale_context_edit_1321_conceal_success_preserves_unreadable_and_requested() {
    let (mut app, key) = fixture();
    imported(&mut app, &key);
    for state in [
        LocalAdjustLoadState::Unreadable,
        LocalAdjustLoadState::Requested,
    ] {
        app.local_adjust_load_states.insert(key.clone(), state);
        let request = EditMaterializeRequest {
            items_generation: app.items_generation,
            input_seq: app.input_seq,
            kind: EditMaterializeKind::Conceal {
                key: app.current_edit_result_key(0),
                purpose: ConcealMaterializePurpose::Display,
            },
        };
        let result = EditMaterializeResult::Ready {
            request,
            payload: EditMaterializePayload::ConcealDisplayEmpty {
                edit_error: None,
                source: Arc::new(egui::ColorImage::filled([2, 2], egui::Color32::WHITE)),
                source_kind: "test",
            },
        };
        app.apply_edit_materialize_result(&egui::Context::default(), 0, result, request);
        assert!(matches!(
            (state, app.local_adjust_load_states.get(&key)),
            (
                LocalAdjustLoadState::Unreadable,
                Some(LocalAdjustLoadState::Unreadable)
            ) | (
                LocalAdjustLoadState::Requested,
                Some(LocalAdjustLoadState::Requested)
            )
        ));
    }
}

#[test]
fn stale_context_edit_1321_snapshot_receives_import_and_bundle_stamps_across_switch() {
    for bundle in [false, true] {
        for write_before_switch in [false, true] {
            let (mut app, key) = fixture();
            let mut old = crate::adjustment::AdjustParams::default();
            old.brightness = 5.0;
            app.adjustment_db
                .as_ref()
                .unwrap()
                .set_page_params(&key, &old)
                .unwrap();
            let prepared = page_edit_snapshot::PageEditSnapshot::load_and_project_stable(
                &app.items,
                page_edit_snapshot::PageEditAvailability::for_app(&app),
                &AtomicBool::new(false),
            )
            .unwrap()
            .unwrap();
            app.install_prepared_page_edits(prepared);
            let order = app.page_edit_snapshot.as_ref().unwrap().order.clone();
            let write = |app: &mut App| {
                if bundle {
                    let mut adjust = crate::adjustment::AdjustParams::default();
                    adjust.brightness = 17.0;
                    PageEditBundle {
                        source_size: [2, 2],
                        adjust: Some(adjust),
                        local_adjust_layers: Some(layers("bundle")),
                        ..Default::default()
                    }
                    .prepare()
                    .unwrap()
                    .apply_atomic(&EditBundleDbPaths::default_data_dir(), &key)
                    .unwrap();
                } else {
                    imported(app, &key);
                }
            };
            if write_before_switch {
                write(&mut app);
            }
            app.rehydrate_main_after_viewer_mode_change();
            assert_eq!(app.adjustment_page_params[&0], old);
            assert!(Arc::ptr_eq(
                &order,
                &app.page_edit_snapshot.as_ref().unwrap().order
            ));
            if !write_before_switch {
                write(&mut app);
            }
            let ctx = egui::Context::default();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                app.poll_page_edit_reconciliation(&ctx);
                if app.adjustment_page_params[&0].brightness == 17.0 {
                    break;
                }
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(app.local_adjust_pages.contains(&0));
        }
    }
}

#[cfg(windows)]
#[test]
fn stale_context_edit_1321_crop_publication_supersedes_other_context_drag() {
    let (mut app, key) = fixture();
    let (old, _) = imported(&mut app, &key);
    let items = app.items.clone();
    let sibling = app.build_window_context_for_test(13211, |owner| {
        owner.items = items;
    });
    for create in [false, true] {
        let before = ExportCropDragSnapshot {
            owner: app.capture_page_edit_owner(0).unwrap(),
            press_frame: 0,
            idx: 0,
            image_size: [2, 2],
            settings: Some(old),
        };
        if create {
            app.export_crop_create_drag = Some(ExportCropCreateDrag {
                start: [0.0, 0.0],
                before,
            });
        } else {
            app.export_crop_drag = Some(ExportCropDrag {
                handle: crate::export_crop::CropHandle::Body,
                base: old.rect,
                before,
            });
        }
        let mut accepted = old;
        accepted.rect.max_y = 1.0;
        app.with_viewer_context_state(sibling, |owner| {
            owner.publish_accepted_crop_page_edits(&key, Some(accepted))
        })
        .unwrap();
        assert!(app.export_crop_drag.is_none());
        assert!(app.export_crop_create_drag.is_none());
        assert!(!app.finish_export_crop_drag(crate::ui_crop::OverlayDragEnd::Escape));
        assert_eq!(app.export_crop_page_settings[&0], accepted);
        app.with_viewer_context_state(sibling, |owner| {
            assert_eq!(owner.export_crop_page_settings[&0], accepted)
        })
        .unwrap();
    }
}

#[test]
fn stale_context_edit_1321_local_terminal_results_clear_requested() {
    let (mut app, key) = fixture();
    for failed in [false, true] {
        app.local_adjust_load_states
            .insert(key.clone(), LocalAdjustLoadState::Requested);
        let request = EditMaterializeRequest {
            items_generation: app.items_generation,
            input_seq: app.input_seq,
            kind: EditMaterializeKind::Local {
                key: app.current_local_adjust_key(0),
                continuation: LocalMaterializeContinuation::Display,
            },
        };
        let result = if failed {
            EditMaterializeResult::Failed {
                request,
                error: "test".into(),
            }
        } else {
            EditMaterializeResult::Cancelled { request }
        };
        app.apply_edit_materialize_result(&egui::Context::default(), 0, result, request);
        assert!(!app.local_adjust_load_states.contains_key(&key));
    }
}

#[cfg(windows)]
#[test]
fn stale_context_edit_1321_publication_invalidates_only_changed_context_indices() {
    let (mut app, key) = fixture();
    let items = app.items.clone();
    let sibling = app.build_window_context_for_test(13212, |owner| {
        owner.items = items;
        for idx in [0, 1] {
            owner.conceal_cache.insert(
                idx,
                ConcealCacheEntry {
                    texture_options: egui::TextureOptions::LINEAR,
                    display_basis: normal_raster_material_basis([2, 2], [2, 2], None, false),
                    pixels: Arc::new(egui::ColorImage::filled([2, 2], egui::Color32::WHITE)),
                    texture: None,
                    generation: 0,
                },
            );
        }
        *owner.compare_preparation =
            ComparePreparationState::WaitingForSource(ComparePrepareRequest {
                current_idx: 0,
                pinned_source_idx: 1,
                output: ComparePrepareOutput::PinnedTexture,
            });
    });
    app.publish_accepted_local_page_edits(&std::collections::HashMap::from([(key, layers("new"))]));
    app.with_viewer_context_state(sibling, |owner| {
        assert!(!owner.conceal_cache.contains_key(&0));
        assert!(owner.conceal_cache.contains_key(&1));
        assert!(owner.compare_preparation.request().is_none());
    })
    .unwrap();
}
