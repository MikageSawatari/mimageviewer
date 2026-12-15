use super::tests::preferences_state_for_test;
use super::*;
use crate::operation_customize_share::OperationCustomizeBundle;
use crate::settings::FullscreenPrimaryClickMode;

#[test]
fn preferences_operation_customize_commit_covers_every_bundle_setting() {
    let defaults = OperationCustomizeBundle::defaults();
    let mut changed = defaults.clone();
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
