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
