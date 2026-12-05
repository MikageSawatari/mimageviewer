use super::*;
use crate::ref_board::hotkey::Hotkey;
use egui_kittest::kittest::{NodeT, Queryable};

fn settings_harness() -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
    let mut app = crate::app::setup_app_for_test();
    app.open_ref_board_settings();
    crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093.0, 614.0))
        .build_ui_state(|ui, app| app.show_ref_board_settings(ui.ctx()), app)
}

#[test]
fn registration_results_follow_draft_key_enabled_and_attempted_operation() {
    use crate::ref_board::service::HotkeyRegistration;
    let mut entry = RefBoardHotkeys::default().menu;
    let mut snapshot = RefBoardSnapshot {
        hotkeys: vec![HotkeyRegistration {
            action: HotkeyAction::Menu,
            key: entry.effective(),
            registered: Some(false),
            error_code: Some(1409),
        }],
        ..Default::default()
    };
    assert_eq!(
        registration_status(&entry, Some(HotkeyAction::Menu), &snapshot),
        RegistrationStatus::Disabled
    );
    entry.enabled = true;
    assert_eq!(
        registration_status(&entry, Some(HotkeyAction::Menu), &snapshot),
        RegistrationStatus::Failed(Some(1409))
    );
    entry.set("F13".parse().unwrap());
    assert_eq!(
        registration_status(&entry, Some(HotkeyAction::Menu), &snapshot),
        RegistrationStatus::Pending
    );
    snapshot.hotkeys[0].key = entry.effective();
    snapshot.hotkeys[0].registered = Some(true);
    assert_eq!(
        registration_status(&entry, Some(HotkeyAction::Menu), &snapshot),
        RegistrationStatus::Registered
    );
    assert_eq!(
        registration_status(&entry, Some(HotkeyAction::NextBoard), &snapshot),
        RegistrationStatus::Pending
    );
    assert_eq!(
        registration_status(&entry, None, &snapshot),
        RegistrationStatus::Unimplemented
    );
}

#[test]
fn settings_open_preserves_draft_and_does_not_start_board_cancel_does_not_apply() {
    let mut harness = settings_harness();
    assert!(harness.state().common_modal_dialog_open());
    assert!(!harness.state().ref_board_service.started_for_test());
    assert!(
        harness
            .state()
            .ref_board_service
            .take_commands_for_test()
            .is_empty()
    );
    harness
        .state_mut()
        .ref_board_settings
        .as_mut()
        .unwrap()
        .hotkeys
        .menu
        .enabled = true;
    harness.state_mut().open_ref_board_settings();
    assert!(
        harness
            .state()
            .ref_board_settings
            .as_ref()
            .unwrap()
            .hotkeys
            .menu
            .enabled
    );
    harness.run_steps(2);
    assert!(
        harness
            .get_by_label("範囲を取り込む 有効")
            .accesskit_node()
            .is_disabled()
    );
    harness.get_by_label("キャンセル").click();
    harness.run_steps(2);
    assert!(harness.state().ref_board_settings.is_none());
    assert!(
        !harness
            .state()
            .settings
            .ref_board_hotkeys
            .resolved()
            .any_enabled()
    );
    assert!(
        harness
            .state()
            .ref_board_service
            .take_commands_for_test()
            .is_empty()
    );
}

#[test]
fn settings_controls_and_footer_fit_small_window_and_ok_applies_enabled_key() {
    let mut harness = settings_harness();
    harness.run_steps(2);
    for label in ["  OK  ", "キャンセル", "メニュー 有効", "次のボード キー"] {
        assert!(
            harness
                .ctx
                .content_rect()
                .contains_rect(harness.get_by_label(label).rect()),
            "{label}"
        );
    }
    harness.get_by_label("メニュー 有効").click();
    harness.run_steps(2);
    assert!(!harness.state().settings.ref_board_hotkeys.menu.enabled);
    harness.get_by_label("  OK  ").click();
    harness.run_steps(2);
    assert!(harness.state().settings.ref_board_hotkeys.menu.enabled);
    assert_eq!(
        harness
            .state()
            .ref_board_service
            .requested_hotkeys_for_test()
            .menu
            .to_string(),
        "Ctrl+Shift+Alt+Z"
    );
}

#[test]
fn same_open_main_settings_request_keeps_draft_and_manager_request_does_not_replace_it() {
    use crate::ref_board::service::{MainWindowTarget, OpenMain};
    let ctx = egui::Context::default();
    let mut app = crate::app::setup_app_for_test();
    app.open_ref_board_settings();
    app.ref_board_settings
        .as_mut()
        .unwrap()
        .hotkeys
        .menu
        .set("F13".parse().unwrap());
    let draft = app.ref_board_settings.as_ref().unwrap().hotkeys.clone();
    let service = app.ref_board_service.clone();
    service.register_main_window(MainWindowTarget {
        hwnd: 1,
        placement: crate::tray::new_placement_slot(),
        context: ctx.clone(),
    });
    for kind in [OpenMain::Settings, OpenMain::Manager] {
        service.request_open_main_with(kind, |_| true);
        app.poll_ref_board_main_request_with_visibility(&ctx, true);
        assert_eq!(app.ref_board_settings.as_ref().unwrap().hotkeys, draft);
        assert!(!app.ref_board_manager_visible());
        assert!(!service.open_main_requested());
    }
}

#[test]
fn ref_board_hotkeys_ui_cannot_remove_last_modifier_for_letters_or_digits() {
    let mut harness = settings_harness();
    for key in ["A", "D0"] {
        for modifier in ["Ctrl", "Shift", "Alt"] {
            let hotkey: Hotkey = format!("{modifier}+{key}").parse().unwrap();
            harness
                .state_mut()
                .ref_board_settings
                .as_mut()
                .unwrap()
                .hotkeys
                .menu
                .set(hotkey);
            harness.run_steps(2);
            let label = format!("メニュー {modifier}");
            assert!(harness.get_by_label(&label).accesskit_node().is_disabled());
            harness.get_by_label(&label).click();
            harness.run_steps(2);
            assert_eq!(
                harness
                    .state()
                    .ref_board_settings
                    .as_ref()
                    .unwrap()
                    .hotkeys
                    .menu
                    .effective(),
                hotkey
            );
        }
    }
    // Removing one of several modifiers is still allowed.
    harness
        .state_mut()
        .ref_board_settings
        .as_mut()
        .unwrap()
        .hotkeys
        .menu
        .set("Ctrl+Alt+A".parse().unwrap());
    harness.run_steps(2);
    harness.get_by_label("メニュー Ctrl").click();
    harness.run_steps(2);
    assert_eq!(
        harness
            .state()
            .ref_board_settings
            .as_ref()
            .unwrap()
            .hotkeys
            .menu
            .effective(),
        "Alt+A".parse().unwrap()
    );
    assert!(
        harness
            .get_by_label("メニュー Alt")
            .accesskit_node()
            .is_disabled()
    );
    // Function keys may have no modifiers.
    harness
        .state_mut()
        .ref_board_settings
        .as_mut()
        .unwrap()
        .hotkeys
        .menu
        .set("Alt+F1".parse().unwrap());
    harness.run_steps(2);
    harness.get_by_label("メニュー Alt").click();
    harness.run_steps(2);
    assert_eq!(
        harness
            .state()
            .ref_board_settings
            .as_ref()
            .unwrap()
            .hotkeys
            .menu
            .effective(),
        "F1".parse().unwrap()
    );
}

#[test]
fn ref_board_hotkeys_ui_adds_ctrl_when_selecting_alphanumeric_without_modifiers() {
    let mut harness = settings_harness();
    for initial in ["none", "F1"] {
        // Both choices are visible without scrolling the popup. Digits use the same
        // validate-then-add-Ctrl path; hotkey.rs covers that digits need a modifier.
        for (choice, expected) in [("A", "Ctrl+A"), ("B", "Ctrl+B")] {
            harness
                .state_mut()
                .ref_board_settings
                .as_mut()
                .unwrap()
                .hotkeys
                .menu
                .set(initial.parse().unwrap());
            harness.run_steps(2);
            harness.get_by_label("メニュー キー").click();
            harness.run_steps(2);
            harness
                .get_by_role(egui::accesskit::Role::ListBox)
                .get_by_role_and_label(egui::accesskit::Role::Button, choice)
                .click();
            harness.run_steps(2);
            assert_eq!(
                harness
                    .state()
                    .ref_board_settings
                    .as_ref()
                    .unwrap()
                    .hotkeys
                    .menu
                    .effective(),
                expected.parse().unwrap()
            );
            assert!(
                harness
                    .get_by_label("メニュー Ctrl")
                    .accesskit_node()
                    .is_disabled()
            );
            // Editing stays in the draft until OK.
            assert_eq!(
                harness.state().settings.ref_board_hotkeys,
                Default::default()
            );
        }
    }
    harness.get_by_label("  OK  ").click();
    harness.run_steps(2);
    assert_eq!(
        harness.state().settings.ref_board_hotkeys.menu.effective(),
        "Ctrl+B".parse().unwrap()
    );
}

#[test]
fn ref_board_hotkeys_ui_render_and_cancel_retain_invalid_saved_value() {
    let mut harness = settings_harness();
    let mut raw = serde_json::to_value(&harness.state().settings.ref_board_hotkeys).unwrap();
    raw["menu"]["key"] = serde_json::json!("F12");
    let hotkeys = serde_json::from_value(raw.clone()).unwrap();
    harness.state_mut().settings.ref_board_hotkeys = hotkeys;
    harness
        .state_mut()
        .ref_board_settings
        .as_mut()
        .unwrap()
        .hotkeys = serde_json::from_value(raw.clone()).unwrap();
    harness.run_steps(2);
    assert_eq!(
        serde_json::to_value(&harness.state().ref_board_settings.as_ref().unwrap().hotkeys)
            .unwrap(),
        raw
    );
    harness.get_by_label("メニュー キー").click();
    harness.run_steps(2);
    harness.get_by_label("A").click();
    harness.run_steps(2);
    harness.get_by_label("キャンセル").click();
    harness.run_steps(2);
    assert_eq!(
        serde_json::to_value(&harness.state().settings.ref_board_hotkeys).unwrap(),
        raw
    );
}
