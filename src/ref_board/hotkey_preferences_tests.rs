use super::*;
use crate::settings::Settings;
use serde_json::json;

#[test]
fn defaults_disabled_candidates_roundtrip_and_enabled_capture_resolves() {
    let mut settings: Settings = serde_json::from_str("{}").unwrap();
    let defaults = settings.ref_board_hotkeys.clone();
    assert!(!defaults.resolved().any_enabled());
    assert_eq!(defaults.menu.effective().to_string(), "Ctrl+Shift+Alt+Z");
    assert_eq!(
        defaults.toggle_display.effective().to_string(),
        "Ctrl+Shift+Alt+X"
    );
    assert_eq!(
        defaults.capture_region.effective().to_string(),
        "Ctrl+Shift+Alt+C"
    );
    settings.ref_board_hotkeys.capture_region.enabled = true;
    assert!(settings.ref_board_hotkeys.resolved().any_enabled());
    assert_eq!(
        settings.ref_board_hotkeys.resolved().capture_region,
        defaults.capture_region.effective()
    );
    settings.ref_board_hotkeys.menu.enabled = true;
    assert!(settings.ref_board_hotkeys.resolved().any_enabled());
    settings.ref_board_hotkeys.menu.enabled = false;
    assert_eq!(settings.ref_board_hotkeys.menu.key, defaults.menu.key);
    let roundtrip: Settings =
        serde_json::from_value(serde_json::to_value(&settings).unwrap()).unwrap();
    assert_eq!(roundtrip.ref_board_hotkeys, settings.ref_board_hotkeys);
}

#[test]
fn legacy_assignments_and_none_are_read_per_entry_without_resetting_siblings() {
    let settings: Settings = serde_json::from_value(json!({"ref_board_hotkeys": {
        "menu": "Ctrl+Shift+Alt+Z", "toggle_display": "none", "toggle_mode": "F13",
        "next_board": {"broken": true}, "previous_board": 42
    }, "grid_cols": 7}))
    .unwrap();
    let keys = &settings.ref_board_hotkeys;
    assert_eq!(keys.resolved().menu.to_string(), "Ctrl+Shift+Alt+Z");
    assert_eq!(keys.resolved().toggle_mode.to_string(), "F13");
    assert!(!keys.toggle_display.enabled);
    assert_eq!(
        keys.toggle_display.effective().to_string(),
        "Ctrl+Shift+Alt+X"
    );
    assert_eq!(keys.next_board, RefBoardHotkeys::default().next_board);
    assert_eq!(
        keys.previous_board,
        RefBoardHotkeys::default().previous_board
    );
    assert_eq!(settings.grid_cols, 7);
}

#[test]
fn invalid_key_raw_values_survive_and_malformed_entries_alone_use_defaults() {
    for key in [json!("A"), json!("Ctrl+Unknown"), json!(null), json!(42)] {
        for enabled in [false, true] {
            let settings: Settings = serde_json::from_value(json!({"ref_board_hotkeys": {
                "menu": {"enabled": enabled, "key": key}, "toggle_display": "F13",
                "toggle_mode": {"enabled": "bad", "key": "F14"}
            }}))
            .unwrap();
            let serialized = serde_json::to_value(&settings.ref_board_hotkeys).unwrap();
            assert_eq!(serialized["menu"], json!({"enabled": enabled, "key": key}));
            assert_eq!(settings.ref_board_hotkeys.resolved().menu, Hotkey::None);
            assert_eq!(
                settings
                    .ref_board_hotkeys
                    .resolved()
                    .toggle_display
                    .to_string(),
                "F13"
            );
            assert_eq!(
                settings.ref_board_hotkeys.toggle_mode,
                RefBoardHotkeys::default().toggle_mode
            );
        }
    }
    let invalid_old: RefBoardHotkeys =
        serde_json::from_value(json!({"menu":"invalid raw"})).unwrap();
    assert_eq!(
        serde_json::to_value(invalid_old).unwrap()["menu"]["key"],
        "invalid raw"
    );
}
