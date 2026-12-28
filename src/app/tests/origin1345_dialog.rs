use super::*;
use crate::ui_dialogs::origin_missing::*;

fn prompt(path: PathBuf, parent_exists: bool) -> Box<OriginMissingPrompt> {
    Box::new(OriginMissingPrompt {
        kind: OriginMissingKind::Collection,
        path,
        page: None,
        parent_exists,
    })
}

#[test]
fn origin1345_dialog_copy_keeps_prompt_list_and_history() {
    let mut app = phase_c_support::setup_app();
    let path = app.tmp.path().join("missing.jpg");
    app.origin_missing_prompt = Some(prompt(path.clone(), true));
    let before = (
        app.current_folder.clone(),
        app.items_generation,
        app.selected,
        app.folder_nav_history_snapshot(),
    );
    let ctx = egui::Context::default();
    let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
        app.apply_origin_missing_action(ctx, OriginMissingAction::CopyPath);
    });
    let expected = path.to_string_lossy().to_string();
    #[cfg(windows)]
    let expected = expected.replace('/', "\\");
    assert!(output.platform_output.commands.iter().any(
        |command| matches!(command, egui::OutputCommand::CopyText(text) if text == &expected)
    ));
    output.drop_without_applying_deltas();
    assert_eq!(app.origin_missing_prompt.as_ref().unwrap().path, path);
    assert_eq!(
        (
            app.current_folder.clone(),
            app.items_generation,
            app.selected,
            app.folder_nav_history_snapshot()
        ),
        before
    );
    assert!(app.folder_pane_open_pending.is_none());
}

#[test]
fn origin1345_dialog_parent_closes_prompt_and_starts_fresh_unselected_jump() {
    let mut app = phase_c_support::setup_app();
    let parent = app.tmp.path().join("original-parent");
    std::fs::create_dir(&parent).unwrap();
    app.origin_missing_prompt = Some(prompt(parent.join("missing.jpg"), true));
    let before = app.current_folder.clone();
    app.apply_origin_missing_action(&egui::Context::default(), OriginMissingAction::OpenParent);
    assert!(app.origin_missing_prompt.is_none());
    assert_eq!(
        app.current_folder, before,
        "scan must retain the displayed source"
    );
    let pending = app
        .folder_pane_open_pending
        .as_ref()
        .expect("normal folder scan");
    assert_eq!(pending.path, parent);
    assert!(matches!(
        pending.purpose,
        FolderOpenScanPurpose::JumpToPhysicalFolder {
            selection: crate::ui_dialogs::context_menu::JumpToFolderSelection::None,
            origin: None,
        }
    ));
}

#[test]
fn origin1345_dialog_disabled_parent_stays_open_and_close_keeps_list() {
    let mut app = phase_c_support::setup_app();
    app.origin_missing_prompt = Some(prompt(app.tmp.path().join("missing.jpg"), false));
    let before = (
        app.current_folder.clone(),
        app.items_generation,
        app.selected,
        app.folder_nav_history_snapshot(),
    );
    let ctx = egui::Context::default();
    app.apply_origin_missing_action(&ctx, OriginMissingAction::OpenParent);
    assert!(app.origin_missing_prompt.is_some());
    assert!(app.folder_pane_open_pending.is_none());
    app.apply_origin_missing_action(&ctx, OriginMissingAction::Close);
    assert!(app.origin_missing_prompt.is_none());
    assert_eq!(
        (
            app.current_folder.clone(),
            app.items_generation,
            app.selected,
            app.folder_nav_history_snapshot()
        ),
        before
    );
}

#[test]
fn origin1345_dialog_ime_enter_escape_do_not_close_or_navigate() {
    let mut app = phase_c_support::setup_app();
    let ctx = egui::Context::default();
    egui_ime::install_ime_input_policy(&ctx);
    app.origin_missing_prompt = Some(prompt(app.tmp.path().join("missing.jpg"), true));
    for key in [egui::Key::Enter, egui::Key::Escape] {
        let input = egui::RawInput {
            events: vec![
                egui::Event::Ime(egui::ImeEvent::Preedit {
                    text: "あ".into(),
                    active_range_chars: None,
                }),
                egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        ctx.run_pass(input, |ctx| {
            assert!(crate::ime_focus::ime_input_active(ctx));
            assert!(!app.dialog_escape_pressed(ctx));
            app.show_origin_missing_dialog(ctx);
        })
        .drop_without_applying_deltas();
        assert!(app.origin_missing_prompt.is_some());
        assert!(app.folder_pane_open_pending.is_none());
    }
}

#[test]
fn origin1345_dialog_is_common_modal_and_blocks_grid_input() {
    let mut app = phase_c_support::setup_app();
    app.last_cell_h = 28.0;
    app.grid_scroll.set_position(56.0);
    // The keyboard owner is cached per pass, so each state gets its own context.
    let wheel_and_keys_blocked = |app: &mut App| {
        let ctx = egui::Context::default();
        let mut blocked = false;
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        ctx.run_pass(input, |ctx| {
            blocked = app
                .keyboard_owner_for_pass(ctx)
                .blocks_legacy_main_shortcuts();
            app.process_scroll(ctx);
        })
        .drop_without_applying_deltas();
        blocked
    };
    app.origin_missing_prompt = Some(prompt(app.tmp.path().join("missing.jpg"), true));
    assert!(app.common_modal_dialog_open());
    assert!(!app.grid_open_from_click_allowed());
    assert!(wheel_and_keys_blocked(&mut app));
    assert_eq!(app.grid_scroll.offset(), 56.0);
    app.apply_origin_missing_action(&egui::Context::default(), OriginMissingAction::Close);
    assert!(!app.common_modal_dialog_open());
    assert!(app.grid_open_from_click_allowed());
    assert!(!wheel_and_keys_blocked(&mut app));
    assert_eq!(app.grid_scroll.offset(), 28.0, "the wheel works again");
}

#[cfg(windows)]
#[test]
fn origin1345_dialog_display_and_clipboard_share_windows_path_text() {
    let mut app = phase_c_support::setup_app();
    let path = PathBuf::from("C:/mixed/separators/file.jpg");
    let displayed = origin_missing_path_text(&path);
    assert_eq!(displayed, "C:\\mixed\\separators\\file.jpg");
    app.origin_missing_prompt = Some(prompt(path, true));
    let ctx = egui::Context::default();
    let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
        app.apply_origin_missing_action(ctx, OriginMissingAction::CopyPath)
    });
    assert!(output.platform_output.commands.iter().any(
        |command| matches!(command, egui::OutputCommand::CopyText(text) if text == &displayed)
    ));
    output.drop_without_applying_deltas();
}
