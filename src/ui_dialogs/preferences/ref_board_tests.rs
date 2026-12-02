use super::*;
use crate::ref_board::hotkey::Hotkey;
use egui_kittest::kittest::{NodeT, Queryable};

#[test]
fn ref_board_hotkeys_ui_cannot_remove_last_modifier_for_letters_or_digits() {
    let mut harness = super::tests::preferences_view_harness(PreferencesPage::RefBoard);
    for key in ["A", "D0"] {
        for modifier in ["Ctrl", "Shift", "Alt"] {
            let hotkey: Hotkey = format!("{modifier}+{key}").parse().unwrap();
            harness
                .state_mut()
                .pref_state
                .as_mut()
                .unwrap()
                .settings
                .ref_board_hotkeys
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
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .ref_board_hotkeys
                    .menu
                    .effective(),
                hotkey
            );
        }
    }
    // Removing one of several modifiers is still allowed.
    harness
        .state_mut()
        .pref_state
        .as_mut()
        .unwrap()
        .settings
        .ref_board_hotkeys
        .menu
        .set("Ctrl+Alt+A".parse().unwrap());
    harness.run_steps(2);
    harness.get_by_label("メニュー Ctrl").click();
    harness.run_steps(2);
    assert_eq!(
        harness
            .state()
            .pref_state
            .as_ref()
            .unwrap()
            .settings
            .ref_board_hotkeys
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
        .pref_state
        .as_mut()
        .unwrap()
        .settings
        .ref_board_hotkeys
        .menu
        .set("Alt+F1".parse().unwrap());
    harness.run_steps(2);
    harness.get_by_label("メニュー Alt").click();
    harness.run_steps(2);
    assert_eq!(
        harness
            .state()
            .pref_state
            .as_ref()
            .unwrap()
            .settings
            .ref_board_hotkeys
            .menu
            .effective(),
        "F1".parse().unwrap()
    );
}

#[test]
fn ref_board_hotkeys_ui_adds_ctrl_when_selecting_alphanumeric_without_modifiers() {
    let mut harness = super::tests::preferences_view_harness(PreferencesPage::RefBoard);
    for initial in ["none", "F1"] {
        // Both choices are visible without scrolling the popup. Digits use the same
        // validate-then-add-Ctrl path; hotkey.rs covers that digits need a modifier.
        for (choice, expected) in [("A", "Ctrl+A"), ("B", "Ctrl+B")] {
            harness
                .state_mut()
                .pref_state
                .as_mut()
                .unwrap()
                .settings
                .ref_board_hotkeys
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
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .ref_board_hotkeys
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
    let mut harness = super::tests::preferences_view_harness(PreferencesPage::RefBoard);
    let mut raw = serde_json::to_value(&harness.state().settings.ref_board_hotkeys).unwrap();
    raw["menu"] = serde_json::json!("F12");
    let hotkeys = serde_json::from_value(raw.clone()).unwrap();
    harness.state_mut().settings.ref_board_hotkeys = hotkeys;
    harness
        .state_mut()
        .pref_state
        .as_mut()
        .unwrap()
        .settings
        .ref_board_hotkeys = serde_json::from_value(raw.clone()).unwrap();
    harness.run_steps(2);
    assert_eq!(
        serde_json::to_value(
            &harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .ref_board_hotkeys
        )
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

#[test]
fn ref_board_hotkeys_ui_all_controls_fit_small_preferences_window() {
    use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};
    let mut harness = super::tests::preferences_view_harness(PreferencesPage::RefBoard);
    harness.run_steps(2);
    let (page, layout) = harness
        .ctx
        .data(|data| {
            data.get_temp::<(PreferencesPage, ScrollLayout)>(egui::Id::unique(
                "preferences_right_panel_layout",
            ))
        })
        .unwrap();
    assert_eq!(page, PreferencesPage::RefBoard);
    layout.assert_height(
        HeightExpectation::Fits,
        harness.ctx.content_rect(),
        harness.ctx.pixels_per_point(),
    );
    assert!(layout.content.x <= layout.inner.width() + 1.0 / harness.ctx.pixels_per_point());
    for operation in [
        "メニュー",
        "付箋を出す / 隠す",
        "見るだけ / 動かせる",
        "次のボード",
        "前のボード",
    ] {
        for control in ["Ctrl", "Shift", "Alt", "キー"] {
            let label = format!("{operation} {control}");
            assert!(
                layout
                    .inner
                    .contains_rect(harness.get_by_label(&label).rect()),
                "{label}"
            );
        }
    }
    for label in ["  OK  ", "キャンセル"] {
        assert!(
            harness
                .ctx
                .content_rect()
                .contains_rect(harness.get_by_label(label).rect()),
            "{label}"
        );
    }
}
