//! Fixed fullscreen Escape must own both deliveries before keymap actions run.
use super::*;

fn seed_history(app: &mut App) {
    app.meta_undo
        .push_undo_from_redo(crate::undo_stack::UndoEntry::Adjustment {
            changes: Vec::new(),
            summary: "fixed Escape routing".into(),
        });
}

fn begin_key_pass(ctx: &egui::Context, key: egui::Key, modifiers: egui::Modifiers) {
    ctx.begin_pass(viewport_raw_input(
        egui::ViewportId::ROOT,
        vec![
            egui::Event::ModifiersChanged(modifiers),
            egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers,
            },
        ],
    ));
    #[cfg(windows)]
    {
        let mut edge = fullscreen_test_key_edge(
            crate::keymap::KeyName::from_egui(key).unwrap().to_vk(),
            0,
            false,
            true,
            false,
        );
        edge.ctrl = modifiers.ctrl;
        edge.shift = modifiers.shift;
        edge.alt = modifiers.alt;
        crate::key_input::set_test_frame(vec![edge]);
    }
}

#[test]
fn section1723_modified_escape_closes_without_undo_in_fullscreen_handler() {
    let _input = crate::key_input::lock_test_input();
    for (chord, modifiers) in [
        ("Shift+Esc", egui::Modifiers::SHIFT),
        ("Alt+Esc", egui::Modifiers::ALT),
        (
            "Shift+Alt+Esc",
            egui::Modifiers::SHIFT | egui::Modifiers::ALT,
        ),
    ] {
        for focused_ui in [false, true] {
            let (mut app, fs_idx, ctx) = setup_fullscreen_fixed_key_test();
            app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
                "[Global]\nUndoLastAction = {chord}\n"
            ));
            seed_history(&mut app);
            begin_key_pass(&ctx, egui::Key::Escape, modifiers);
            if focused_ui {
                ctx.memory_mut(|memory| {
                    memory.request_focus(egui::Id::unique("non-text-control"));
                });
            }
            let action = app.handle_fs_key_input(&ctx, fs_idx, false);
            assert!(action.close, "{chord}, focused_ui={focused_ui}");
            assert!(!action.close_to_page_list);
            assert_eq!(app.meta_undo.undo_len(), 1, "{chord}");
            assert_eq!(app.meta_undo.redo_len(), 0, "{chord}");
            assert!(!ctx.input(|input| input.key_pressed(egui::Key::Escape)));
            ctx.end_pass().drop_without_applying_deltas();
            #[cfg(windows)]
            crate::key_input::clear_test_frame();
        }
    }
}

#[test]
fn section1723_ctrl_z_undo_and_plain_escape_close_stay_separate() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, fs_idx, ctx) = setup_fullscreen_fixed_key_test();
    app.keymap = crate::keymap::Keymap::from_ini_str("[Global]\nUndoLastAction = Ctrl+Z\n");
    seed_history(&mut app);
    begin_key_pass(&ctx, egui::Key::Z, egui::Modifiers::CTRL);
    let action = app.handle_fs_key_input(&ctx, fs_idx, false);
    assert!(!action.close);
    assert_eq!(app.meta_undo.undo_len(), 0);
    assert_eq!(app.meta_undo.redo_len(), 1);
    ctx.end_pass().drop_without_applying_deltas();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();

    // A fresh pass carries a fresh Escape, independently of the Undo delivery.
    seed_history(&mut app);
    begin_key_pass(&ctx, egui::Key::Escape, egui::Modifiers::NONE);
    let action = app.handle_fs_key_input(&ctx, fs_idx, false);
    assert!(action.close);
    assert_eq!(app.meta_undo.undo_len(), 1);
    assert_eq!(app.meta_undo.redo_len(), 1);
    ctx.end_pass().drop_without_applying_deltas();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
}

#[test]
fn section1723_ctrl_escape_remains_assignable_in_fullscreen_handler() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, fs_idx, ctx) = setup_fullscreen_fixed_key_test();
    app.keymap = crate::keymap::Keymap::from_ini_str("[Global]\nUndoLastAction = Ctrl+Esc\n");
    seed_history(&mut app);
    begin_key_pass(&ctx, egui::Key::Escape, egui::Modifiers::CTRL);
    let action = app.handle_fs_key_input(&ctx, fs_idx, false);
    assert!(!action.close);
    assert_eq!(app.meta_undo.undo_len(), 0);
    assert_eq!(app.meta_undo.redo_len(), 1);
    ctx.end_pass().drop_without_applying_deltas();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
}

#[test]
fn section1723_fixed_escape_does_not_also_dispatch_back_to_list() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, fs_idx, ctx) = setup_fullscreen_fixed_key_test();
    app.current_folder = Some(app.tmp.path().join("escape-book.zip"));
    app.keymap = crate::keymap::Keymap::from_ini_str("[FsCommon]\nFsBackToList = Shift+Esc\n");
    begin_key_pass(&ctx, egui::Key::Escape, egui::Modifiers::SHIFT);
    let action = app.handle_fs_key_input(&ctx, fs_idx, false);
    assert!(action.close);
    assert!(!action.close_to_page_list);
    ctx.end_pass().drop_without_applying_deltas();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
}
