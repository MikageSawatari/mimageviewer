//! §1.1449: quitting mIV must commit an open conceal or text edit exactly like
//! leaving the mode. Every quit route ends in `App::on_exit`.
//!
//! Not fixed yet. On 2026-12-31 both `*_quit_saves` tests failed (nothing was
//! saved) and the other three passed.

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
