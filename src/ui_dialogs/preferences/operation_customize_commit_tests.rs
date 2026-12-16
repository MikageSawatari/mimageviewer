//! 三者解決を残すための単体回帰。複数の編集 state や外部更新を直接作るケースは、
//! §1.1018 段4の入口排他後は製品の UI では起きない併存を検査している。
//! 現在のグループ単位の解決を維持する検査であり、併存を許す仕様や、別項目同士の
//! 更新を細かい粒度で合成する仕様を要求するものではない。

use super::tests::preferences_state_for_test;
use super::*;
use crate::operation_customize_share::OperationCustomizeBundle;
use crate::settings::FullscreenPrimaryClickMode;

#[test]
fn preferences_operation_customize_commit_covers_every_bundle_setting() {
    let defaults = OperationCustomizeBundle::defaults();
    let changed = changed_operation_bundle();

    // An added bundle setting must also have a non-default regression fixture.
    let default_values = serde_json::to_value(&defaults).unwrap();
    let changed_values = serde_json::to_value(&changed).unwrap();
    for (field, value) in changed_values.as_object().unwrap() {
        if matches!(
            field.as_str(),
            "format" | "format_version" | "app_version" | "exported_at" | "label"
        ) {
            continue;
        }
        assert_ne!(value, &default_values[field], "add a fixture for {field}");
    }

    let mut live = Settings::default();
    let mut draft = preferences_state_for_test(&live);
    changed.apply_to(&mut live);
    let mut expected = changed;
    expected.menu_layout = draft.settings.menu_layout.clone();
    expected.context_menu_layout = draft.settings.context_menu_layout.clone();
    prepare_preferences_state_settings_for_commit(&mut draft, &mut live);
    assert!(OperationCustomizeBundle::from_settings(&draft.settings).settings_eq(&expected));
}

fn changed_operation_bundle() -> OperationCustomizeBundle {
    let mut changed = OperationCustomizeBundle::defaults();
    // Model current settings after startup migration. Settings::load() marks
    // legacy keymap migration complete and rewrites mouse button profiles when
    // mouse_nav_prompt_done is false; that is separate from commit persistence.
    changed.keymap.legacy_ini_migration_done = true;
    changed.ring_shortcuts.mouse_nav_prompt_done = true;
    changed.keymap.overrides = vec![crate::keymap::KeyBindingOverride {
        action: "GridPin".into(),
        chords: vec!["Q".into()],
    }];
    changed.ring_shortcuts.mouse_ring_help_visible = false;
    changed.ring_shortcuts.video_normal_wheel_action =
        crate::ring_shortcut::VideoNormalWheelActionId::Seek;
    changed.ring_shortcuts.video_normal_wheel_seek_secs = 17;
    changed.ring_shortcuts.video_normal_wheel_alt_seek_secs = 23;
    changed
        .menu_layout
        .hidden_commands
        .push("SettingsOperationCustomize".into());
    changed.context_menu_layout.set_visible(
        crate::context_menu_model::ContextMenuItemId::CopyPath,
        false,
    );
    changed.gamepad_enabled = false;
    changed.fullscreen_primary_click = FullscreenPrimaryClickMode::DoubleClickClose;
    changed
}

#[test]
fn preferences_operation_customize_external_bundle_survives_untouched_ok() {
    let mut app = crate::app::setup_app_for_test();
    app.operation_customize_state = Some(Box::new(preferences_state_for_test(&app.settings)));
    app.show_operation_customize = true;
    let imported = changed_operation_bundle();
    // The same live apply boundary as Settings Restore import/reset completion.
    app.apply_operation_customize_bundle(imported.clone());

    let state = app.operation_customize_state.take().unwrap();
    app.apply_operation_customize_state(state);
    assert!(OperationCustomizeBundle::from_settings(&app.settings).settings_eq(&imported));
    // Verify the actual saved values through a separate connection before
    // Settings::load() runs startup migrations and their optional writeback.
    assert_eq!(crate::data_dir::get().as_path(), app.tmp.path());
    let persisted = crate::settings_db::SettingsDb::open(app.tmp.path())
        .unwrap()
        .load_into_settings()
        .unwrap();
    assert!(OperationCustomizeBundle::from_settings(&persisted).settings_eq(&imported));
    assert!(OperationCustomizeBundle::from_settings(&Settings::load()).settings_eq(&imported));
}

#[test]
fn preferences_operation_customize_external_bundle_closes_without_discard_prompt() {
    let mut app = crate::app::setup_app_for_test();
    app.operation_customize_state = Some(Box::new(preferences_state_for_test(&app.settings)));
    app.show_operation_customize = true;
    let imported = changed_operation_bundle();
    app.apply_operation_customize_bundle(imported.clone());

    app.request_close_operation_customize_dialog();
    assert!(!app.show_operation_customize_discard_confirm);
    assert!(!app.show_operation_customize);
    assert!(app.operation_customize_state.is_none());
    assert!(OperationCustomizeBundle::from_settings(&app.settings).settings_eq(&imported));
}

#[test]
fn preferences_operation_customize_local_wheel_edit_keeps_external_ring_changes() {
    let mut app = crate::app::setup_app_for_test();
    let mut operation = preferences_state_for_test(&app.settings);
    operation.settings.ring_shortcuts.video_normal_wheel_action =
        crate::ring_shortcut::VideoNormalWheelActionId::AdjustVolume;
    let wheel = operation
        .settings
        .ring_shortcuts
        .video_normal_wheel_settings();
    let mut expected = changed_operation_bundle();
    app.apply_operation_customize_bundle(expected.clone());
    expected
        .ring_shortcuts
        .set_video_normal_wheel_settings(wheel);

    app.apply_operation_customize_state(Box::new(operation));
    assert!(OperationCustomizeBundle::from_settings(&app.settings).settings_eq(&expected));
}

#[test]
fn preferences_operation_customize_edited_groups_win_over_external_bundle() {
    let mut app = crate::app::setup_app_for_test();
    let mut operation = preferences_state_for_test(&app.settings);
    changed_operation_bundle().apply_to(&mut operation.settings);
    let mut imported = OperationCustomizeBundle::from_settings(&app.settings);
    imported.keymap.overrides = vec![crate::keymap::KeyBindingOverride {
        action: "GridPin".into(),
        chords: vec!["F13".into()],
    }];
    imported.ring_shortcuts.mouse_gesture_help_visible = false;
    app.apply_operation_customize_bundle(imported.clone());
    let mut expected = OperationCustomizeBundle::from_settings(&operation.settings);
    expected.menu_layout = imported.menu_layout;
    expected.context_menu_layout = imported.context_menu_layout;
    app.operation_customize_state = Some(Box::new(operation));
    assert!(app.operation_customize_dialog_has_unsaved_changes());

    let operation = app.operation_customize_state.take().unwrap();
    app.apply_operation_customize_state(operation);
    assert!(OperationCustomizeBundle::from_settings(&app.settings).settings_eq(&expected));
}

#[test]
fn preferences_operation_customize_gamepad_disabled_survives_ok() {
    let mut app = crate::app::setup_app_for_test();
    app.settings.gamepad_enabled = true;
    app.pref_state = Some(Box::new(preferences_state_for_test(&app.settings)));
    let mut operation = preferences_state_for_test(&app.settings);
    operation.settings.gamepad_enabled = false;
    app.apply_operation_customize_state(Box::new(operation));
    assert!(!app.preferences_dialog_has_unsaved_changes());

    app.commit_preferences_dialog(&egui::Context::default());
    assert!(!app.settings.gamepad_enabled);
    assert!(!Settings::load().gamepad_enabled);
}

#[test]
fn preferences_operation_customize_primary_click_live_change_survives_ok() {
    let mut app = crate::app::setup_app_for_test();
    app.settings.fullscreen_primary_click = FullscreenPrimaryClickMode::PageTurn;
    app.pref_state = Some(Box::new(preferences_state_for_test(&app.settings)));
    let mut operation = preferences_state_for_test(&app.settings);
    operation.settings.fullscreen_primary_click = FullscreenPrimaryClickMode::DoubleClickClose;
    app.apply_operation_customize_state(Box::new(operation));
    assert!(!app.preferences_dialog_has_unsaved_changes());

    app.commit_preferences_dialog(&egui::Context::default());
    assert_eq!(
        app.settings.fullscreen_primary_click,
        FullscreenPrimaryClickMode::DoubleClickClose
    );
    assert_eq!(
        Settings::load().fullscreen_primary_click,
        FullscreenPrimaryClickMode::DoubleClickClose
    );
}

#[test]
fn preferences_operation_customize_primary_click_resolves_all_session_values() {
    let modes = [
        FullscreenPrimaryClickMode::PageTurn,
        FullscreenPrimaryClickMode::DoubleClickClose,
    ];
    for initial in modes {
        for edited in modes {
            for current in modes {
                let mut live = Settings::default();
                live.fullscreen_primary_click = initial;
                let mut draft = preferences_state_for_test(&live);
                assert_eq!(draft.initial_fullscreen_primary_click, initial);
                draft.settings.fullscreen_primary_click = edited;
                live.fullscreen_primary_click = current;
                prepare_preferences_state_settings_for_commit(&mut draft, &mut live);
                assert_eq!(
                    draft.settings.fullscreen_primary_click,
                    if edited == initial { current } else { edited },
                    "initial={initial:?}, edited={edited:?}, live={current:?}"
                );
            }
        }
    }
}
