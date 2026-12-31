//! §1.1449: quitting mIV must commit an open conceal or text edit exactly like
//! leaving the mode. Every quit route ends in `App::on_exit`.

use super::unreadable_edit_record_tests::{
    fixture, mask_row, materialize_conceal_and_poll, objects, shapes,
};
use super::*;

fn quit(app: &mut App) {
    eframe::App::on_exit(app);
}

fn assert_conceal_saved(end: impl FnOnce(&mut App)) {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    let key = env.page_path_key(0).unwrap();
    assert!(materialize_conceal_and_poll(&mut env, &ctx));
    assert!(env.conceal_mode);
    env.conceal_shapes = shapes();
    assert!(mask_row(&env, true, &key).is_none());
    end(&mut env);
    let row = mask_row(&env, true, &key).expect("the open conceal edit must be saved");
    assert_eq!(row.3, crate::mask_db::shapes_to_json(&shapes()));
}

/// Control: leaving the mode saves, so a failure below is about quitting only.
#[test]
fn exit_edit_1449_conceal_mode_exit_saves() {
    assert_conceal_saved(App::reset_conceal_mode);
}

#[test]
fn exit_edit_1449_conceal_quit_saves() {
    assert_conceal_saved(quit);
}

fn assert_text_saved(end: impl FnOnce(&mut App)) {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    let key = env.page_path_key(0).unwrap();
    env.enter_text_mode(0);
    assert!(env.text_mode);
    env.comic_docs.insert(key.clone(), objects());
    env.text_dirty_at = Some(std::time::Instant::now());
    assert!(env.comic_db.as_ref().unwrap().get_raw(&key).is_none());
    end(&mut env);
    assert_eq!(
        env.comic_db.as_ref().unwrap().get(&key),
        Some(objects()),
        "the open text edit must be saved"
    );
}

#[test]
fn exit_edit_1449_text_mode_exit_saves() {
    assert_text_saved(App::reset_text_mode);
}

#[test]
fn exit_edit_1449_text_quit_saves() {
    assert_text_saved(quit);
}

/// The eraser saves only on Apply. Quitting must keep discarding a draft.
#[test]
fn exit_edit_1449_unapplied_erase_is_discarded_on_quit() {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    let key = env.page_path_key(0).unwrap();
    env.enter_erase_mode(0);
    assert!(env.erase_mode);
    env.erase_mask = Some(vec![true; 24]);
    quit(&mut env);
    assert!(mask_row(&env, false, &key).is_none());
}

#[derive(Clone, Copy, Debug)]
enum Draft {
    Conceal,
    Text,
}

const DRAFTS: [Draft; 2] = [Draft::Conceal, Draft::Text];

impl Draft {
    // Model the working state after tool entry. The original tests above also
    // exercise the real entry/materialization paths.
    fn open(self, app: &mut App, idx: usize) {
        app.fullscreen_idx = Some(idx);
        match self {
            Self::Conceal => {
                app.conceal_mode = true;
                app.conceal_mask_size = [4, 6];
                app.conceal_mask = Some(vec![false; 24]);
                app.conceal_shapes = shapes();
            }
            Self::Text => {
                app.text_mode = true;
                let key = app.page_path_key(idx).unwrap();
                app.comic_docs.insert(key, objects());
                app.text_dirty_at = Some(std::time::Instant::now());
            }
        }
    }

    fn seed_saved(self, app: &mut App, idx: usize) {
        match self {
            Self::Conceal => app.save_conceal_with_sidecar(idx, &[false; 24], &shapes(), 4, 6),
            Self::Text => {
                let key = app.page_path_key(idx).unwrap();
                app.save_comic_objects(idx, &key, &objects());
            }
        }
    }

    fn assert_saved(self, app: &App, key: &str) {
        match self {
            Self::Conceal => {
                let (bitmap, vectors, size) = app
                    .conceal_db
                    .as_ref()
                    .unwrap()
                    .get_full_checked(key)
                    .unwrap()
                    .expect("conceal draft must be saved");
                assert_eq!(bitmap, vec![false; 24]);
                assert_eq!(vectors, shapes());
                assert_eq!(size, [4, 6]);
            }
            Self::Text => assert_eq!(app.comic_db.as_ref().unwrap().get(key), Some(objects())),
        }
    }

    fn assert_mode_active(self, app: &App) {
        match self {
            Self::Conceal => assert!(app.conceal_mode),
            Self::Text => assert!(app.text_mode),
        }
    }
}

fn assert_no_rows(env: &super::tests::phase_c_support::AppTestEnv, key: &str) {
    assert!(mask_row(env, true, key).is_none());
    assert!(env.comic_db.as_ref().unwrap().get_raw(key).is_none());
}

#[test]
fn exit_edit_1449_spread_right_page_only() {
    for draft in DRAFTS {
        let ctx = egui::Context::default();
        let mut env = fixture(&ctx);
        let left = env.page_path_key(0).unwrap();
        let right = env.page_path_key(1).unwrap();
        // Preserve the exact stored bytes of the other page in both stores.
        env.save_conceal_with_sidecar(0, &[true; 24], &[], 4, 6);
        let mut original_left = objects();
        original_left[0].id = 99;
        env.save_comic_objects(0, &left, &original_left);
        let left_conceal = mask_row(&env, true, &left).unwrap();
        let left_text = env.comic_db.as_ref().unwrap().get_raw(&left).unwrap();
        draft.open(&mut env, 1);
        let pivot = PageEditSpreadPivot {
            saved_mode: crate::settings::SpreadMode::Ltr,
            pair: (0, 1),
            navigation_anchor_idx: 0,
        };
        match draft {
            Draft::Conceal => env.conceal_spread_ctx = Some(pivot),
            Draft::Text => env.text_spread_ctx = Some(pivot),
        }
        assert_no_rows(&env, &right);
        quit(&mut env);
        draft.assert_saved(&env, &right);
        assert_eq!(mask_row(&env, true, &left), Some(left_conceal));
        assert_eq!(
            env.comic_db.as_ref().unwrap().get_raw(&left),
            Some(left_text)
        );
        assert_eq!(env.fullscreen_idx, Some(1));
        assert_eq!(env.spread_mode, crate::settings::SpreadMode::Single);
        draft.assert_mode_active(&env);
        let saved_pivot = match draft {
            Draft::Conceal => env.conceal_spread_ctx,
            Draft::Text => env.text_spread_ctx,
        }
        .expect("process exit must not consume the spread pivot");
        assert_eq!(saved_pivot.pair, pivot.pair);
        assert_eq!(
            saved_pivot.navigation_anchor_idx,
            pivot.navigation_anchor_idx
        );
    }
}

#[cfg(windows)]
#[test]
fn exit_edit_1449_linked_foreground_window_uses_its_page_key() {
    for draft in DRAFTS {
        let ctx = egui::Context::default();
        let mut env = fixture(&ctx);
        let main = env.viewer_context_main();
        let main_key = env.page_path_key(0).unwrap();
        let window_item = env.items[1].clone();
        let window_key = env.page_path_key(1).unwrap();
        let folder = env.current_folder.clone();
        let window = env.build_active_context_for_test(Some(1449), DetachedSource::Image, |app| {
            app.items = vec![window_item];
            app.thumbnails = vec![ThumbnailState::Pending];
            app.image_metas = vec![None];
            app.visible_indices = vec![0];
            app.current_folder = folder;
            app.viewer_presentation = ViewerPresentation::DetachedWindow;
            app.detached_viewer_independent_active = false;
            app.spread_mode = crate::settings::SpreadMode::Single;
        });
        env.mount_foreground_context_for_test(window);
        assert_ne!(main, window);
        assert_eq!(
            env.with_viewer_context_state(main, |app| app.page_path_key(0))
                .unwrap(),
            Some(main_key.clone())
        );
        draft.open(&mut env, 0);
        assert_eq!(env.foreground_viewer_context_id(), Some(window));
        assert!(env.page_edit_tools_owned_by_projected_context());
        assert_eq!(env.page_path_key(0).as_deref(), Some(window_key.as_str()));
        assert_no_rows(&env, &main_key);
        assert_no_rows(&env, &window_key);
        quit(&mut env);
        draft.assert_saved(&env, &window_key);
        assert_no_rows(&env, &main_key);
    }
}

#[cfg(windows)]
#[test]
fn exit_edit_1449_independent_window_records_generations_and_undo_unchanged() {
    for draft in DRAFTS {
        let ctx = egui::Context::default();
        let mut env = fixture(&ctx);
        let foreground_key = env.page_path_key(0).unwrap();
        let sibling_key = env.page_path_key(1).unwrap();
        let sibling_item = env.items[1].clone();
        let sibling_path = sibling_item.drag_source_path().unwrap().to_path_buf();
        env.save_conceal_with_sidecar(1, &[true; 24], &[], 4, 6);
        let mut original_sibling = objects();
        original_sibling[0].id = 99;
        env.save_comic_objects(1, &sibling_key, &original_sibling);
        let conceal_before = mask_row(&env, true, &sibling_key).unwrap();
        let text_before = env
            .comic_db
            .as_ref()
            .unwrap()
            .get_raw(&sibling_key)
            .unwrap();
        let sibling = env.push_window_context_for_test(&ctx, 1449, |app| {
            app.items = vec![sibling_item];
            app.thumbnails = vec![ThumbnailState::Pending];
            app.image_metas = vec![None];
            app.visible_indices = vec![0];
            app.fullscreen_idx = Some(0);
            app.detached_viewer_independent_active = true;
            app.viewer_presentation = ViewerPresentation::DetachedWindow;
            app.conceal_mask_generation.insert(0, 1449);
            app.input_generation.insert(0, 1449);
        });
        let generations = |app: &mut App| {
            (
                app.items_generation,
                app.conceal_mask_generation.clone(),
                app.input_generation.clone(),
            )
        };
        let before = env.with_viewer_context_state(sibling, generations).unwrap();
        draft.open(&mut env, 0);
        // Meta Undo is shared, so retain a marker for the sibling's stable page.
        let change = crate::undo_stack::RatingChange {
            path_key: sibling_key.clone(),
            source_path: sibling_path,
            meta: None,
            xmp_target: None,
            before: 1,
            after: 2,
        };
        env.meta_undo.push(crate::undo_stack::UndoEntry::Rating {
            changes: vec![change.clone()],
            origin: None,
            summary: "sibling undo".into(),
        });
        quit(&mut env);
        draft.assert_saved(&env, &foreground_key);
        assert_eq!(mask_row(&env, true, &sibling_key), Some(conceal_before));
        assert_eq!(
            env.comic_db.as_ref().unwrap().get_raw(&sibling_key),
            Some(text_before)
        );
        assert_eq!(
            env.with_viewer_context_state(sibling, generations).unwrap(),
            before
        );
        assert_eq!(env.meta_undo.undo_len(), 1);
        let Some(crate::undo_stack::UndoEntry::Rating {
            changes, summary, ..
        }) = env.meta_undo.peek_undo()
        else {
            panic!("sibling undo must be retained");
        };
        assert_eq!(changes.as_slice(), &[change]);
        assert_eq!(summary, "sibling undo");
    }
}

fn disk_sidecar_items(
    folder: &std::path::Path,
) -> std::collections::BTreeMap<String, crate::sidecar::SidecarEntry> {
    let bytes = std::fs::read(folder.join(crate::sidecar::SIDECAR_FILENAME)).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    serde_json::from_value(json["items"].clone()).unwrap()
}

#[test]
fn exit_edit_1449_empty_draft_deletes_db_and_sidecar_entry() {
    for draft in DRAFTS {
        let ctx = egui::Context::default();
        let mut env = fixture(&ctx);
        env.settings.sidecar_backup_enabled = true;
        let key = env.page_path_key(0).unwrap();
        let (folder, rel) = env.sidecar_coords(0).unwrap();
        let (_, keep_rel) = env.sidecar_coords(1).unwrap();
        draft.seed_saved(&mut env, 0);
        draft.seed_saved(&mut env, 1);
        env.flush_all_sidecars();
        crate::sidecar::wait_for_pending_writes();
        draft.assert_saved(&env, &key);
        assert!(disk_sidecar_items(&folder).contains_key(&rel));
        draft.open(&mut env, 0);
        match draft {
            Draft::Conceal => env.conceal_shapes.clear(),
            Draft::Text => env.comic_docs.get_mut(&key).unwrap().clear(),
        }
        quit(&mut env);
        assert_no_rows(&env, &key);
        let items = disk_sidecar_items(&folder);
        assert!(!items.contains_key(&rel));
        assert!(items.contains_key(&keep_rel));
    }
}

#[test]
fn exit_edit_1449_sidecar_contains_same_edit_after_quit() {
    for draft in DRAFTS {
        let ctx = egui::Context::default();
        let mut env = fixture(&ctx);
        env.settings.sidecar_backup_enabled = true;
        let key = env.page_path_key(0).unwrap();
        let (folder, rel) = env.sidecar_coords(0).unwrap();
        draft.open(&mut env, 0);
        assert_no_rows(&env, &key);
        quit(&mut env);
        draft.assert_saved(&env, &key);
        let items = disk_sidecar_items(&folder);
        match draft {
            Draft::Conceal => {
                let mask = items[&rel].conceal.as_ref().unwrap();
                let row = mask_row(&env, true, &key).unwrap();
                assert_eq!(mask.decode(), Some(row.0));
                assert_eq!((i64::from(mask.w), i64::from(mask.h)), (row.1, row.2));
                assert_eq!(crate::mask_db::shapes_to_json(&mask.vectors), row.3);
            }
            Draft::Text => assert_eq!(items[&rel].comic, env.comic_db.as_ref().unwrap().get(&key)),
        }
    }
}

#[cfg(windows)]
#[test]
fn exit_edit_1449_open_edit_saved_before_dsp_wait() {
    for draft in DRAFTS {
        let ctx = egui::Context::default();
        let mut env = fixture(&ctx);
        let key = env.page_path_key(0).unwrap();
        draft.open(&mut env, 0);
        assert_no_rows(&env, &key);
        let mut waited = false;
        env.on_exit_inner_with_dsp_wait(|app, _deadline| {
            draft.assert_saved(app, &key);
            waited = true;
            false
        });
        assert!(waited);
    }
}

#[test]
fn exit_edit_1449_tray_persist_keeps_open_draft_unsaved() {
    for draft in DRAFTS {
        let ctx = egui::Context::default();
        let mut env = fixture(&ctx);
        let key = env.page_path_key(0).unwrap();
        env.save_conceal_with_sidecar(0, &[true; 24], &[], 4, 6);
        let mut original = objects();
        original[0].id = 99;
        env.save_comic_objects(0, &key, &original);
        let conceal_before = mask_row(&env, true, &key).unwrap();
        let text_before = env.comic_db.as_ref().unwrap().get_raw(&key).unwrap();
        draft.open(&mut env, 0);
        env.persist_window_state_and_flush(PersistScope::ProcessKeepsRunning);
        draft.assert_mode_active(&env);
        assert_eq!(mask_row(&env, true, &key), Some(conceal_before));
        assert_eq!(
            env.comic_db.as_ref().unwrap().get_raw(&key),
            Some(text_before)
        );
        match draft {
            Draft::Conceal => assert_eq!(env.conceal_shapes, shapes()),
            Draft::Text => assert_eq!(env.comic_docs[&key], objects()),
        }
    }
}

#[test]
fn exit_edit_1449_unchanged_resized_conceal_keeps_original_row() {
    for with_shapes in [false, true] {
        let ctx = egui::Context::default();
        let mut env = fixture(&ctx);
        let key = env.page_path_key(0).unwrap();
        let mut bitmap = vec![false; 8 * 12];
        // A single pixel at an odd coordinate disappears on downsampling.
        bitmap[7] = true;
        let mut vectors = if with_shapes { shapes() } else { Vec::new() };
        for shape in &mut vectors {
            shape.scale_xy(2.0, 2.0);
        }
        env.conceal_db
            .as_ref()
            .unwrap()
            .set_raw(
                &key,
                &crate::mask_db::compress_mask(&bitmap),
                crate::mask_db::shapes_to_json(&vectors).as_deref(),
                8,
                12,
            )
            .unwrap();
        let before = mask_row(&env, true, &key).unwrap();
        assert!(materialize_conceal_and_poll(&mut env, &ctx));
        assert!(env.conceal_mode);
        assert_eq!(env.conceal_mask_size, [8, 12]);
        assert_eq!(env.conceal_mask.as_ref(), Some(&bitmap));
        assert_eq!(env.conceal_shapes, vectors);
        quit(&mut env);
        assert_eq!(mask_row(&env, true, &key), Some(before));
    }
}

#[test]
fn section1453_noop_entry_exit_and_resolution_change_keep_sidecar_bytes() {
    for exit_while_editing in [false, true] {
        let ctx = egui::Context::default();
        let mut env = fixture(&ctx);
        env.settings.sidecar_backup_enabled = true;
        let key = env.page_path_key(0).unwrap();
        let (folder, _) = env.sidecar_coords(0).unwrap();
        let mut bitmap = vec![false; 63];
        bitmap[62] = true;
        env.save_conceal_with_sidecar(0, &bitmap, &[], 7, 9);
        env.flush_all_sidecars();
        crate::sidecar::wait_for_pending_writes();
        let path = folder.join(crate::sidecar::SIDECAR_FILENAME);
        let before = std::fs::read(&path).unwrap();
        let row = mask_row(&env, true, &key);
        assert!(materialize_conceal_and_poll(&mut env, &ctx));
        assert_eq!(env.conceal_mask_size, [7, 9]);
        for size in [[12, 17], [3, 4], [9, 13]] {
            let pixels = Arc::new(egui::ColorImage::filled(size, egui::Color32::WHITE));
            let Some(FsCacheEntry::Static {
                pixels: current, ..
            }) = env.fs_cache.get_mut(&0)
            else {
                panic!("fixture must have a source to replace");
            };
            *current = pixels;
            assert_eq!(env.current_raw_source_pixels(0).unwrap().resolution(), size);
            assert!(env.conceal_draft_matches_saved(0));
        }
        if exit_while_editing {
            assert!(env.conceal_mode);
            quit(&mut env);
        } else {
            env.reset_conceal_mode();
            env.flush_all_sidecars();
            crate::sidecar::wait_for_pending_writes();
            assert_eq!(mask_row(&env, true, &key), row);
            assert_eq!(std::fs::read(&path).unwrap(), before);
            quit(&mut env);
        }
        assert_eq!(mask_row(&env, true, &key), row);
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}

fn covering_subtract_shape(size: [usize; 2]) -> crate::mask_db::Shape {
    let [w, h] = size.map(|value| value as f32);
    crate::mask_db::Shape::Rect {
        op: crate::mask_db::ShapeOp::Subtract,
        center: (w / 2.0, h / 2.0),
        half_w: w,
        half_h: h,
        rotation_rad: 0.0,
    }
}

#[test]
fn section1453_composite_empty_edit_deletes_record_sidecar_and_presence() {
    for bitmap_painted in [true, false] {
        let ctx = egui::Context::default();
        let mut env = fixture(&ctx);
        env.settings.sidecar_backup_enabled = true;
        let key = env.page_path_key(0).unwrap();
        let (folder, rel) = env.sidecar_coords(0).unwrap();
        let (_, keep_rel) = env.sidecar_coords(1).unwrap();
        env.save_conceal_with_sidecar(0, &[true; 24], &[], 4, 6);
        env.save_conceal_with_sidecar(1, &[true; 24], &[], 4, 6);
        env.flush_all_sidecars();
        crate::sidecar::wait_for_pending_writes();
        assert!(mask_row(&env, true, &key).is_some());
        assert!(disk_sidecar_items(&folder)[&rel].conceal.is_some());
        assert!(env.conceal_pages.contains(&0));
        assert!(env.conceal_page_keys.contains(&key));

        assert!(materialize_conceal_and_poll(&mut env, &ctx));
        env.conceal_mask = Some(vec![bitmap_painted; 24]);
        env.conceal_shapes = vec![covering_subtract_shape([4, 6])];
        env.reset_conceal_mode();
        env.flush_all_sidecars();
        crate::sidecar::wait_for_pending_writes();
        assert!(mask_row(&env, true, &key).is_none());
        let items = disk_sidecar_items(&folder);
        assert!(!items.contains_key(&rel));
        assert!(items[&keep_rel].conceal.is_some());
        assert!(!env.conceal_pages.contains(&0));
        assert!(!env.conceal_page_keys.contains(&key));
    }
}

#[test]
fn section1453_existing_subpixel_add_shape_is_saved_even_if_native_raster_empty() {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    let key = env.page_path_key(0).unwrap();
    assert!(materialize_conceal_and_poll(&mut env, &ctx));
    let line = crate::mask_db::Shape::Line {
        op: crate::mask_db::ShapeOp::Add,
        kind: crate::mask_db::LineKind::Horizontal,
        p0: (0.0, 2.0),
        p1: (4.0, 2.0),
        thickness: 0.4,
    };
    env.conceal_shapes = vec![line];
    assert!(App::composite_is_empty(
        env.conceal_mask.as_ref().unwrap(),
        &[line],
        4,
        6
    ));
    env.reset_conceal_mode();
    assert!(mask_row(&env, true, &key).is_some());
    assert!(materialize_conceal_and_poll(&mut env, &ctx));
    assert_eq!(env.conceal_shapes, vec![line]);
}

#[test]
fn section1453_clicking_thin_shape_handles_preserves_geometry_and_row_bytes() {
    use crate::mask_db::{LineKind, Shape, ShapeOp};
    use crate::vector_edit::{
        HoverTarget, apply_drag_with_minimum, begin_drag, compute_handle_layout,
    };
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    let key = env.page_path_key(0).unwrap();
    let mut shapes = Vec::new();
    for op in [ShapeOp::Add, ShapeOp::Subtract] {
        shapes.push(Shape::Line {
            op,
            kind: LineKind::Horizontal,
            p0: (2.0, 5.0),
            p1: (14.0, 5.0),
            thickness: 1.0,
        });
        shapes.push(Shape::Rect {
            op,
            center: (7.0, 10.0),
            half_w: 0.7,
            half_h: 1.5,
            rotation_rad: 0.47,
        });
        shapes.push(Shape::Ellipse {
            op,
            center: (7.0, 15.0),
            rx: 0.8,
            ry: 1.2,
            rotation_rad: 0.7,
        });
    }
    env.save_conceal_with_sidecar(0, &[false; 16 * 24], &shapes, 16, 24);
    let row = mask_row(&env, true, &key).unwrap();
    assert!(materialize_conceal_and_poll(&mut env, &ctx));
    assert_eq!(env.conceal_mask_size, [16, 24]);
    assert_eq!(env.conceal_entry_image_size, [4, 6]);
    for (idx, base) in shapes.iter().copied().enumerate() {
        let layout = compute_handle_layout(&base, 0.25);
        let mut handles = Vec::new();
        if let Some([p0, p1]) = layout.endpoints {
            handles.push((HoverTarget::Endpoint { which_p1: false }, p0));
            handles.push((HoverTarget::Endpoint { which_p1: true }, p1));
        }
        if let Some(p) = layout.line_thickness_handle {
            handles.push((HoverTarget::LineThickness, p));
        }
        if let Some(points) = layout.corners {
            for (i, p) in points.into_iter().enumerate() {
                handles.push((HoverTarget::Corner { idx: i as u8 }, p));
            }
        }
        if let Some(points) = layout.edge_midpoints {
            for (i, p) in points.into_iter().enumerate() {
                handles.push((HoverTarget::EdgeMidpoint { idx: i as u8 }, p));
            }
        }
        if let Some(p) = layout.rotate_handle {
            handles.push((HoverTarget::RotateHandle, p));
        }
        for (handle, p) in handles {
            // A hit can be slightly off the center of the handle.
            let origin = (p.0 + 0.05, p.1 - 0.05);
            let drag = begin_drag(handle, idx, base, origin);
            let result = apply_drag_with_minimum(&drag, origin, &egui::Modifiers::NONE, 4.0);
            assert_eq!(result, base, "click changed {handle:?}");
            env.conceal_shapes[idx] = result;
            match drag {
                crate::vector_edit::DragState::Resize { anchor, .. }
                    if matches!(handle, HoverTarget::Corner { .. }) =>
                {
                    let resized = apply_drag_with_minimum(
                        &drag,
                        (anchor.0 + 0.01, anchor.1 + 0.01),
                        &egui::Modifiers::NONE,
                        4.0,
                    );
                    match (base, resized) {
                        (
                            Shape::Rect {
                                half_w: a,
                                half_h: b,
                                ..
                            },
                            Shape::Rect {
                                half_w: c,
                                half_h: d,
                                ..
                            },
                        ) => assert_eq!((a, b), (c, d)),
                        (
                            Shape::Ellipse { rx: a, ry: b, .. },
                            Shape::Ellipse { rx: c, ry: d, .. },
                        ) => assert_eq!((a, b), (c, d)),
                        _ => panic!("resize must keep shape kind"),
                    }
                }
                crate::vector_edit::DragState::LineThickness { .. } => {
                    let resized = apply_drag_with_minimum(
                        &drag,
                        (origin.0, 5.0),
                        &egui::Modifiers::NONE,
                        4.0,
                    );
                    let Shape::Line { thickness, .. } = resized else {
                        panic!("expected line")
                    };
                    assert_eq!(thickness, 1.0);
                }
                _ => {}
            }
        }
    }
    assert_eq!(env.conceal_shapes, shapes);
    env.reset_conceal_mode();
    assert_eq!(mask_row(&env, true, &key), Some(row));
}

#[test]
fn section1453_empty_display_keeps_saved_record_presence() {
    for in_memory in [false, true] {
        for composite_empty in [false, true] {
            let ctx = egui::Context::default();
            let mut env = fixture(&ctx);
            let key = env.page_path_key(0).unwrap();
            let size = [8, 12];
            let bitmap = vec![composite_empty; size[0] * size[1]];
            let shapes = if composite_empty {
                vec![covering_subtract_shape(size)]
            } else {
                Vec::new()
            };
            let mask_source = if in_memory {
                env.conceal_mode = true;
                env.conceal_preview_active = true;
                env.conceal_mask_size = size;
                env.conceal_mask = Some(bitmap.clone());
                env.conceal_shapes = shapes.clone();
                ConcealMaterializeMask::Memory {
                    bitmap,
                    shapes,
                    size,
                }
            } else {
                env.conceal_db
                    .as_ref()
                    .unwrap()
                    .set_raw(
                        &key,
                        &crate::mask_db::compress_mask(&bitmap),
                        crate::mask_db::shapes_to_json(&shapes).as_deref(),
                        size[0],
                        size[1],
                    )
                    .unwrap();
                env.conceal_pages.insert(0);
                env.conceal_page_keys.insert(key.clone());
                ConcealMaterializeMask::Database {
                    path: env.tmp.path().join("conceal.db"),
                    page_key: key.clone(),
                }
            };
            let request = EditMaterializeRequest {
                items_generation: env.items_generation,
                input_seq: env.input_seq,
                kind: EditMaterializeKind::Conceal {
                    key: env.current_edit_result_key(0),
                    purpose: ConcealMaterializePurpose::Display,
                },
            };
            let source = env.current_raw_source_pixels(0).unwrap();
            let result = run_conceal_materialize(
                request,
                source.clone(),
                "fs",
                mask_source,
                Some(crate::conceal::ConcealPreset::default()),
                Arc::new(AtomicBool::new(false)),
            );
            match &result {
                EditMaterializeResult::Ready {
                    payload:
                        EditMaterializePayload::ConcealDisplayReady {
                            image,
                            edit_error: None,
                            ..
                        },
                    ..
                } => assert_eq!(image, source.as_ref()),
                _ => panic!("readable empty conceal must complete its display stage"),
            }
            assert!(env.apply_edit_materialize_result(&ctx, 0, result, request));
            assert_eq!(env.conceal_pages.contains(&0), !in_memory);
            assert_eq!(env.conceal_page_keys.contains(&key), !in_memory);
            let cached = &env.conceal_cache[&0];
            assert_eq!(cached.generation, env.conceal_generation);
            assert_eq!(cached.pixels.as_ref(), source.as_ref());
            assert!(env.ensure_conceal_texture(&ctx, 0).is_some());
            assert!(!env.local_adjust_pending.contains_key(&0));
            let assembled = env.assemble_edit_result_pixels(&ctx, 0).unwrap();
            assert_eq!(assembled.as_ref(), source.as_ref());
            assert!(!env.local_adjust_pending.contains_key(&0));
        }
    }
}

// A no-op import deletion provides a FIFO ACK for all earlier preview commands.
// Explicit edit deletion emits Invalidated even for an absent preview row.
fn preview_invalidations(app: &App) -> Vec<String> {
    let service = app.edit_preview_cache.as_ref().expect("preview service");
    service
        .invalidator()
        .delete_imported(Vec::new())
        .unwrap()
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap()
        .unwrap();
    let mut keys = Vec::new();
    while let Ok(event) = service.try_recv() {
        if let crate::edit_preview_cache::EditPreviewEvent::Invalidated { item_key } = event {
            keys.push(item_key);
        }
    }
    keys
}

#[test]
fn exit_edit_1449_only_changed_draft_invalidates_preview() {
    for draft in DRAFTS {
        for saved in [false, true] {
            for changed in [false, true] {
                let ctx = egui::Context::default();
                let mut env = fixture(&ctx);
                let key = env.page_path_key(0).unwrap();
                if saved {
                    draft.seed_saved(&mut env, 0);
                }
                match draft {
                    Draft::Conceal => {
                        assert!(materialize_conceal_and_poll(&mut env, &ctx));
                        if changed {
                            env.conceal_mask.as_mut().unwrap()[0] = true;
                        }
                    }
                    Draft::Text => {
                        env.enter_text_mode(0);
                        if changed {
                            let mut edited = objects();
                            edited[0].id = 99;
                            env.comic_docs.insert(key.clone(), edited);
                            env.text_dirty_at = Some(std::time::Instant::now());
                        }
                    }
                }
                draft.assert_mode_active(&env);
                let conceal_before = mask_row(&env, true, &key);
                let text_before = env.comic_db.as_ref().unwrap().get_raw(&key);
                preview_invalidations(&env);
                quit(&mut env);
                let expected = if changed { vec![key.clone()] } else { vec![] };
                assert_eq!(
                    preview_invalidations(&env),
                    expected,
                    "{draft:?} saved={saved} changed={changed}"
                );
                if !changed {
                    assert_eq!(mask_row(&env, true, &key), conceal_before);
                    assert_eq!(env.comic_db.as_ref().unwrap().get_raw(&key), text_before);
                }
            }
        }
    }
}

#[test]
fn exit_edit_1449_same_key_conceal_switch_preserves_draft() {
    assert_same_key_conceal_switch_preserves_draft([4, 6], [8, 12], 0.0);
}

#[test]
fn exit_edit_1449_same_key_conceal_noninteger_resize_keeps_saved_row() {
    assert_same_key_conceal_switch_preserves_draft([26, 52], [44, 88], 0.0);
}

#[test]
fn exit_edit_1449_same_key_conceal_rotated_rect_nonuniform_resize_keeps_saved_row() {
    assert_same_key_conceal_switch_preserves_draft([26, 52], [44, 78], 0.4);
}

fn assert_same_key_conceal_switch_preserves_draft(
    source_size: [usize; 2],
    target_size: [usize; 2],
    rotation_rad: f32,
) {
    let [source_w, source_h] = source_size;
    for saved in [false, true] {
        let ctx = egui::Context::default();
        let mut env = fixture(&ctx);
        let zip_path = env.tmp.path().join("same-key.zip");
        env.items = vec![
            GridItem::ZipImage {
                zip_path: zip_path.clone(),
                entry_name: "Page.png".into(),
            },
            GridItem::ZipImage {
                zip_path,
                entry_name: "page.png".into(),
            },
        ];
        let key = env.page_path_key(0).unwrap();
        assert_eq!(env.page_path_key(1).as_ref(), Some(&key));
        for (idx, size) in [source_size, target_size].into_iter().enumerate() {
            let pixels = Arc::new(egui::ColorImage::filled(size, egui::Color32::WHITE));
            env.fs_cache.insert(
                idx,
                FsCacheEntry::Static {
                    preview: None,
                    pdf_rerender_failures: Vec::new(),
                    pdf_metadata: None,
                    tex: ctx.load_texture(
                        format!("same-key-{idx}"),
                        pixels.clone(),
                        Default::default(),
                    ),
                    pixels,
                    source_dims: Some(size),
                    load_seq: 0,
                    animation: crate::fs_animation::StaticAnimationState::Still,
                },
            );
        }
        if saved {
            env.save_conceal_with_sidecar(
                0,
                &vec![true; source_w * source_h],
                &[],
                source_w,
                source_h,
            );
        }
        assert!(materialize_conceal_and_poll(&mut env, &ctx));
        assert!(env.conceal_mode);
        // The draft stays in the outgoing page's pixel space even for noninteger ratios.
        let edited_mask: Vec<bool> = (0..source_w * source_h)
            .map(|i| i % source_w >= source_w / 2)
            .collect();
        let mut edited_shapes = shapes();
        let crate::mask_db::Shape::Rect {
            rotation_rad: rotation,
            ..
        } = &mut edited_shapes[0]
        else {
            panic!("fixture must contain a rectangle");
        };
        *rotation = rotation_rad;
        env.conceal_mask = Some(edited_mask.clone());
        env.conceal_shapes = edited_shapes.clone();
        env.conceal_spread_ctx = Some(PageEditSpreadPivot {
            saved_mode: crate::settings::SpreadMode::Ltr,
            pair: (0, 1),
            navigation_anchor_idx: 0,
        });
        for idx in [0, 1] {
            let pixels = Arc::new(egui::ColorImage::filled([1, 1], egui::Color32::RED));
            let texture = ctx.load_texture(
                format!("old-conceal-{idx}"),
                (*pixels).clone(),
                Default::default(),
            );
            let generation = env.conceal_generation;
            env.conceal_cache
                .insert(idx, ConcealCacheEntry::raster(pixels, texture, generation));
        }
        let target_pixels = env.current_raw_source_pixels(1).unwrap();
        let switch = env
            .page_edit_target_switch_request(PageEditTargetSwitchTool::Conceal, 1)
            .unwrap();
        let request = EditMaterializeRequest {
            items_generation: env.items_generation,
            input_seq: env.input_seq,
            kind: EditMaterializeKind::Conceal {
                key: env.current_edit_result_key(1),
                purpose: ConcealMaterializePurpose::Switch { request: switch },
            },
        };
        // Use the real worker's result captured before the outgoing save.
        let result = run_conceal_materialize(
            request,
            target_pixels,
            "fs",
            ConcealMaterializeMask::Database {
                path: env.tmp.path().join("conceal.db"),
                page_key: key.clone(),
            },
            None,
            Arc::new(AtomicBool::new(false)),
        );
        let EditMaterializeResult::Ready {
            payload:
                EditMaterializePayload::ConcealEnter {
                    size,
                    source,
                    source_kind,
                    mask,
                    shapes: stale_shapes,
                },
            ..
        } = result
        else {
            panic!("switch worker must return the saved mask")
        };
        assert_eq!(mask, vec![saved; size[0] * size[1]]);
        assert!(stale_shapes.is_empty());
        assert!(env.complete_conceal_target_switch(
            switch,
            source,
            source_kind,
            mask,
            stale_shapes,
            size,
        ));
        assert!(!env.conceal_cache.contains_key(&0));
        assert!(!env.conceal_cache.contains_key(&1));
        assert_eq!(env.fullscreen_idx, Some(1));
        assert!(env.conceal_mode);
        assert_eq!(env.conceal_mask_size, source_size);
        assert_eq!(env.conceal_entry_image_size, target_size);
        assert_eq!(env.conceal_mask.as_ref(), Some(&edited_mask));
        assert_eq!(env.conceal_shapes, edited_shapes);
        let before_exit = mask_row(&env, true, &key).unwrap();
        assert!(env.conceal_draft_matches_saved(1));
        assert!(env.conceal_pages.contains(&0));
        assert!(env.conceal_pages.contains(&1));
        for target_idx in [0, 1] {
            let pixels = env.current_raw_source_pixels(target_idx).unwrap();
            let switch = env
                .page_edit_target_switch_request(PageEditTargetSwitchTool::Conceal, target_idx)
                .unwrap();
            let saved = env
                .conceal_db
                .as_ref()
                .unwrap()
                .get_full_checked(&key)
                .unwrap();
            let (mask, shapes, size) =
                crate::conceal_db::ConcealDb::working_mask(saved, pixels.resolution(), None)
                    .unwrap();
            assert!(env.complete_conceal_target_switch(switch, pixels, "fs", mask, shapes, size));
            assert_eq!(env.conceal_mask_size, source_size);
            assert_eq!(env.conceal_mask.as_ref(), Some(&edited_mask));
            assert_eq!(mask_row(&env, true, &key), Some(before_exit.clone()));
        }
        env.reset_conceal_mode();
        assert_eq!(mask_row(&env, true, &key), Some(before_exit.clone()));
        let preset = crate::conceal::ConcealPreset {
            conceal_type: crate::conceal::ConcealType::BlackFill,
            fill_opacity_percent: 100,
            ..Default::default()
        };
        for idx in [0, 1] {
            let source = env.current_raw_source_pixels(idx).unwrap();
            let request = EditMaterializeRequest {
                items_generation: env.items_generation,
                input_seq: env.input_seq,
                kind: EditMaterializeKind::Conceal {
                    key: env.current_edit_result_key(idx),
                    purpose: ConcealMaterializePurpose::Display,
                },
            };
            let cancel = Arc::new(AtomicBool::new(false));
            let expected_mask = crate::conceal_db::composite_for_image(
                &edited_mask,
                &edited_shapes,
                source_size,
                source.resolution(),
                cancel.as_ref(),
            )
            .unwrap();
            let expected =
                crate::conceal_compose::compose_with_preset(&source, &expected_mask, &preset);
            let result = run_conceal_materialize(
                request,
                source,
                "fs",
                ConcealMaterializeMask::Database {
                    path: env.tmp.path().join("conceal.db"),
                    page_key: key.clone(),
                },
                Some(preset.clone()),
                cancel,
            );
            let EditMaterializeResult::Ready {
                payload: EditMaterializePayload::ConcealDisplayReady { image, .. },
                ..
            } = result
            else {
                panic!("saved draft must render on both pages")
            };
            assert_eq!(image, expected);
        }
        quit(&mut env);
        assert_eq!(mask_row(&env, true, &key), Some(before_exit));
        let (bitmap, vectors, size) = env
            .conceal_db
            .as_ref()
            .unwrap()
            .get_full_checked(&key)
            .unwrap()
            .unwrap();
        assert_eq!(bitmap, edited_mask);
        assert_eq!(vectors, edited_shapes);
        assert_eq!(size, source_size);
    }
}

#[test]
fn section1453_same_key_explicit_delete_invalidates_peer_before_switch() {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    let zip_path = env.tmp.path().join("same-key-delete.zip");
    env.items = vec![
        GridItem::ZipImage {
            zip_path: zip_path.clone(),
            entry_name: "Page.png".into(),
        },
        GridItem::ZipImage {
            zip_path,
            entry_name: "page.png".into(),
        },
    ];
    let key = env.page_path_key(0).unwrap();
    assert_eq!(env.page_path_key(1).as_ref(), Some(&key));
    env.conceal_mode = true;
    env.fullscreen_idx = Some(0);
    env.conceal_spread_ctx = Some(PageEditSpreadPivot {
        saved_mode: crate::settings::SpreadMode::Ltr,
        pair: (0, 1),
        navigation_anchor_idx: 0,
    });
    env.conceal_mask_size = [4, 6];
    env.conceal_mask = Some(vec![true; 24]);
    env.save_conceal_with_sidecar(0, &[true; 24], &[], 4, 6);
    assert!(env.conceal_pages.contains(&1));
    let pixels = Arc::new(egui::ColorImage::filled([1, 1], egui::Color32::BLACK));
    let texture = ctx.load_texture("old-peer", (*pixels).clone(), Default::default());
    let generation = env.conceal_generation;
    env.conceal_cache
        .insert(1, ConcealCacheEntry::raster(pixels, texture, generation));
    env.delete_all_conceal_mask();
    assert!(!env.conceal_pages.contains(&1));
    assert!(!env.conceal_cache.contains_key(&1));
    assert!(env.conceal_draft_matches_saved(0));
    assert!(mask_row(&env, true, &key).is_none());
}

#[cfg(windows)]
#[test]
fn section1453_same_key_spread_writes_do_not_touch_independent_window() {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    let sibling_items = env.items.clone();
    let sibling = env.push_window_context_for_test(&ctx, 1453, |app| {
        app.items = sibling_items;
        app.thumbnails = vec![ThumbnailState::Pending; 2];
        app.image_metas = vec![None; 2];
        app.visible_indices = vec![0, 1];
        app.fullscreen_idx = Some(0);
        app.detached_viewer_independent_active = true;
        app.viewer_presentation = ViewerPresentation::DetachedWindow;
        app.conceal_pages = [0, 1].into_iter().collect();
        app.conceal_mask_generation.insert(0, 111);
        app.conceal_mask_generation.insert(1, 222);
        for idx in [0, 1] {
            let pixels = Arc::new(egui::ColorImage::filled([1, 1], egui::Color32::RED));
            let tex = ctx.load_texture(
                format!("sibling-mask-{idx}"),
                (*pixels).clone(),
                Default::default(),
            );
            app.conceal_cache.insert(
                idx,
                ConcealCacheEntry::raster(pixels, tex, app.conceal_generation),
            );
        }
    });
    let snapshot = |app: &mut App| {
        let entries: Vec<_> = [0, 1]
            .into_iter()
            .map(|idx| {
                let entry = &app.conceal_cache[&idx];
                (
                    entry.generation,
                    entry.texture.as_ref().unwrap().id(),
                    entry.pixels.clone(),
                )
            })
            .collect();
        (
            app.conceal_pages.clone(),
            app.conceal_mask_generation.clone(),
            app.conceal_generation,
            entries,
        )
    };
    let before = env.with_viewer_context_state(sibling, snapshot).unwrap();
    let zip_path = env.tmp.path().join("same-key-foreground.zip");
    env.items = vec![
        GridItem::ZipImage {
            zip_path: zip_path.clone(),
            entry_name: "Page.png".into(),
        },
        GridItem::ZipImage {
            zip_path,
            entry_name: "page.png".into(),
        },
    ];
    let key = env.page_path_key(0).unwrap();
    assert_eq!(env.page_path_key(1).as_ref(), Some(&key));
    env.conceal_mode = true;
    env.fullscreen_idx = Some(0);
    env.conceal_spread_ctx = Some(PageEditSpreadPivot {
        saved_mode: crate::settings::SpreadMode::Ltr,
        pair: (0, 1),
        navigation_anchor_idx: 0,
    });
    env.conceal_mask_size = [4, 6];
    env.conceal_mask = Some(vec![true; 24]);
    for save in [true, false] {
        if save {
            env.save_conceal_with_sidecar(0, &[true; 24], &[], 4, 6);
        } else {
            env.delete_all_conceal_mask();
        }
        assert_eq!(env.conceal_pages.contains(&0), save);
        assert_eq!(env.conceal_pages.contains(&1), save);
        assert_eq!(mask_row(&env, true, &key).is_some(), save);
        let after = env.with_viewer_context_state(sibling, snapshot).unwrap();
        assert_eq!(after.0, before.0);
        assert_eq!(after.1, before.1);
        assert_eq!(after.2, before.2);
        for (a, b) in after.3.iter().zip(&before.3) {
            assert_eq!(a.0, b.0);
            assert_eq!(a.1, b.1);
            assert!(Arc::ptr_eq(&a.2, &b.2));
        }
    }
}

#[cfg(windows)]
#[test]
fn exit_edit_1449_temporary_projection_cannot_commit_foreground_draft() {
    for draft in DRAFTS {
        let ctx = egui::Context::default();
        let mut env = fixture(&ctx);
        let foreground_key = env.page_path_key(0).unwrap();
        let sibling_key = env.page_path_key(1).unwrap();
        let sibling_item = env.items[1].clone();
        let sibling = env.build_window_context_for_test(1449, |app| {
            app.items = vec![sibling_item];
            app.thumbnails = vec![ThumbnailState::Pending];
            app.image_metas = vec![None];
            app.visible_indices = vec![0];
            app.fullscreen_idx = Some(0);
        });
        draft.open(&mut env, 0);
        // Text working documents are keyed; give the temporary page a document
        // too so an incorrectly admitted save would be observable for either tool.
        env.comic_docs.insert(sibling_key.clone(), objects());
        env.with_viewer_context_state(sibling, |app| {
            assert!(!app.page_edit_tools_owned_by_projected_context());
            assert_eq!(app.page_path_key(0).as_ref(), Some(&sibling_key));
            app.commit_open_page_edits_for_exit();
        })
        .unwrap();
        assert_no_rows(&env, &foreground_key);
        assert_no_rows(&env, &sibling_key);
        assert!(env.page_edit_tools_owned_by_projected_context());
        quit(&mut env);
        draft.assert_saved(&env, &foreground_key);
        assert_no_rows(&env, &sibling_key);
    }
}

#[cfg(windows)]
#[test]
fn exit_edit_1449_real_tray_hide_keeps_detached_draft_unsaved() {
    for draft in DRAFTS {
        let ctx = egui::Context::default();
        let mut env = fixture(&ctx);
        let key = env.page_path_key(0).unwrap();
        env.main_hwnd = None;
        assert!(env.tray_controller.is_none());
        env.window_visible = true;
        env.viewer_presentation = ViewerPresentation::DetachedWindow;
        draft.open(&mut env, 0);
        assert_no_rows(&env, &key);
        env.hide_to_tray(&ctx);
        assert!(!env.window_visible);
        draft.assert_mode_active(&env);
        assert_no_rows(&env, &key);
        match draft {
            Draft::Conceal => assert_eq!(env.conceal_shapes, shapes()),
            Draft::Text => assert_eq!(env.comic_docs[&key], objects()),
        }
    }
}
