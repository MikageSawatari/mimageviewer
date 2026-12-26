//! Each operation page uses the real App dialog and an uncommitted draft.
use super::*;
fn open(app: &mut App, tab: OperationCustomizeTab, settings: OperationSettingsTab) {
    let mut state = PreferencesState::for_dialog_stability(&app.settings, PreferencesPage::General);
    state.operation_tab = tab;
    state.operation_settings_tab = settings;

    app.operation_customize_state = Some(Box::new(state));
    app.show_operation_customize = true;
}
pub(super) fn tabs() -> Vec<Choice> {
    // preferences.rs::draw_operation_customize_tabs: every destination has its own case.
    [
        "設定",
        "コマンド一覧",
        "リングショートカット",
        "キーボード",
        "マウスジェスチャ",
        "ゲームパッド",
    ]
    .into_iter()
    .map(|text| {
        Choice::skip(
            Role::Button,
            text,
            "Each operation page has a dedicated case",
        )
    })
    .collect()
}
fn behavior(app: &mut App, _: &egui::Context) {
    open(
        app,
        OperationCustomizeTab::Settings,
        OperationSettingsTab::Behavior,
    );
}
fn right_drag(app: &mut App, _: &egui::Context) {
    open(
        app,
        OperationCustomizeTab::Settings,
        OperationSettingsTab::RightDrag,
    );
}
fn mouse_buttons(app: &mut App, _: &egui::Context) {
    open(
        app,
        OperationCustomizeTab::Settings,
        OperationSettingsTab::MouseButtons,
    );
}
fn gamepad_device(app: &mut App, _: &egui::Context) {
    open(
        app,
        OperationCustomizeTab::Settings,
        OperationSettingsTab::Gamepad,
    );
}
fn commands(app: &mut App, _: &egui::Context) {
    open(
        app,
        OperationCustomizeTab::Commands,
        OperationSettingsTab::Behavior,
    );
}
fn ring(app: &mut App, _: &egui::Context) {
    open(
        app,
        OperationCustomizeTab::RingShortcut,
        OperationSettingsTab::Behavior,
    );
}
fn keyboard(app: &mut App, _: &egui::Context) {
    open(
        app,
        OperationCustomizeTab::Keyboard,
        OperationSettingsTab::Behavior,
    );
}
fn mouse_gesture(app: &mut App, _: &egui::Context) {
    open(
        app,
        OperationCustomizeTab::MouseGesture,
        OperationSettingsTab::Behavior,
    );
}
fn gamepad(app: &mut App, _: &egui::Context) {
    open(
        app,
        OperationCustomizeTab::Gamepad,
        OperationSettingsTab::Behavior,
    );
}
fn discard(app: &mut App, _: &egui::Context) {
    behavior(app, &egui::Context::default());
    app.show_operation_customize_discard_confirm = true;
}
pub(super) fn cases() -> Vec<Case> {
    let mut result = Vec::new();
    {
        let mut case = make(
            "operation_customize_behavior",
            "operation_customize",
            // preferences.rs::show_operation_customize_dialog explicitly sets .id("operation_customize_dialog_v2").
            || egui::Id::unique("operation_customize_dialog_v2"),
            "操作カスタマイズ",
            behavior,
        );
        case.choices = tabs();
        // preferences.rs::draw_operation_settings_page: each subpage has its own case.
        for text in [
            "動作",
            "右ドラッグ・右クリック",
            "マウスボタン",
            "ゲームパッド",
        ] {
            case.choices.push(Choice::skip(
                Role::Button,
                text,
                "Subpage has a dedicated case",
            ));
        }
        // preferences/pages.rs:2699: modifies only the operation draft.
        case.choices.push(Choice::click(
            Role::CheckBox,
            "右ドラッグのリングショートカットガイドを表示する",
        ));
        // preferences/pages.rs:2703: modifies only the operation draft.
        case.choices.push(Choice::click(
            Role::CheckBox,
            "マウスジェスチャの登録一覧 / 入力中表示を表示する",
        ));
        // preferences/pages.rs:2707: modifies only the operation draft.
        case.choices.push(Choice::click(
            Role::CheckBox,
            "マウスジェスチャ実行後の通知を表示する",
        ));
        result.push(case);
    }
    {
        let mut case = make(
            "operation_customize_right_drag",
            "operation_customize",
            // preferences.rs::show_operation_customize_dialog explicitly sets .id("operation_customize_dialog_v2").
            || egui::Id::unique("operation_customize_dialog_v2"),
            "操作カスタマイズ",
            right_drag,
        );
        case.choices = tabs();
        // preferences.rs::draw_operation_settings_page: each subpage has its own case.
        for text in [
            "動作",
            "右ドラッグ・右クリック",
            "マウスボタン",
            "ゲームパッド",
        ] {
            case.choices.push(Choice::skip(
                Role::Button,
                text,
                "Subpage has a dedicated case",
            ));
        }
        // preferences/pages.rs:2750: modifies only the operation draft.
        case.choices.push(Choice::click(
            Role::CheckBox,
            "ファイル上で右ドラッグを始めたとき、そのファイルを選択",
        ));
        result.push(case);
    }
    {
        let mut case = make(
            "operation_customize_mouse_buttons",
            "operation_customize",
            // preferences.rs::show_operation_customize_dialog explicitly sets .id("operation_customize_dialog_v2").
            || egui::Id::unique("operation_customize_dialog_v2"),
            "操作カスタマイズ",
            mouse_buttons,
        );
        case.choices = tabs();
        // preferences.rs::draw_operation_settings_page: each subpage has its own case.
        for text in [
            "動作",
            "右ドラッグ・右クリック",
            "マウスボタン",
            "ゲームパッド",
        ] {
            case.choices.push(Choice::skip(
                Role::Button,
                text,
                "Subpage has a dedicated case",
            ));
        }
        // preferences/pages.rs:2871: modifies only the operation draft.
        case.choices.push(Choice::click(
            Role::RadioButton,
            "クリックでページを送る (既定)",
        ));
        // preferences/pages.rs:2876: modifies only the operation draft.
        case.choices.push(Choice::click(
            Role::RadioButton,
            "クリックでは送らず、ダブルクリックで閉じる",
        ));
        result.push(case);
    }
    {
        let mut case = make(
            "operation_customize_gamepad_device",
            "operation_customize",
            // preferences.rs::show_operation_customize_dialog explicitly sets .id("operation_customize_dialog_v2").
            || egui::Id::unique("operation_customize_dialog_v2"),
            "操作カスタマイズ",
            gamepad_device,
        );
        case.choices = tabs();
        // preferences.rs::draw_operation_settings_page: each subpage has its own case.
        for text in [
            "動作",
            "右ドラッグ・右クリック",
            "マウスボタン",
            "ゲームパッド",
        ] {
            case.choices.push(Choice::skip(
                Role::Button,
                text,
                "Subpage has a dedicated case",
            ));
        }
        // preferences/pages.rs:2774: modifies only the operation draft.
        case.choices.push(Choice::click(
            Role::CheckBox,
            "ゲームパッドの操作を受け付ける",
        ));
        result.push(case);
    }
    {
        let mut case = make(
            "operation_customize_commands",
            "operation_customize",
            // preferences.rs::show_operation_customize_dialog explicitly sets .id("operation_customize_dialog_v2").
            || egui::Id::unique("operation_customize_dialog_v2"),
            "操作カスタマイズ",
            commands,
        );
        case.choices = tabs();
        result.push(case);
    }
    {
        let mut case = make(
            "operation_customize_ring",
            "operation_customize",
            // preferences.rs::show_operation_customize_dialog explicitly sets .id("operation_customize_dialog_v2").
            || egui::Id::unique("operation_customize_dialog_v2"),
            "操作カスタマイズ",
            ring,
        );
        case.choices = tabs();
        // preferences.rs::draw_ring_context_tabs / draw_gamepad_context_tabs: local context only.
        for context in crate::ring_shortcut::RingShortcutContext::all() {
            case.choices
                .push(Choice::click(Role::Button, context.label()));
        }
        result.push(case);
    }
    {
        let mut case = make(
            "operation_customize_keyboard",
            "operation_customize",
            // preferences.rs::show_operation_customize_dialog explicitly sets .id("operation_customize_dialog_v2").
            || egui::Id::unique("operation_customize_dialog_v2"),
            "操作カスタマイズ",
            keyboard,
        );
        case.choices = tabs();
        result.push(case);
    }
    {
        let mut case = make(
            "operation_customize_mouse_gesture",
            "operation_customize",
            // preferences.rs::show_operation_customize_dialog explicitly sets .id("operation_customize_dialog_v2").
            || egui::Id::unique("operation_customize_dialog_v2"),
            "操作カスタマイズ",
            mouse_gesture,
        );
        case.choices = tabs();
        // preferences.rs::draw_mouse_gesture_context_tabs: local context only.
        for context in crate::ring_shortcut::RightDragContext::all() {
            case.choices
                .push(Choice::click(Role::Button, context.label()));
        }
        result.push(case);
    }
    {
        let mut case = make(
            "operation_customize_gamepad",
            "operation_customize",
            // preferences.rs::show_operation_customize_dialog explicitly sets .id("operation_customize_dialog_v2").
            || egui::Id::unique("operation_customize_dialog_v2"),
            "操作カスタマイズ",
            gamepad,
        );
        case.choices = tabs();
        // preferences.rs::draw_ring_context_tabs / draw_gamepad_context_tabs: local context only.
        for context in crate::ring_shortcut::RingShortcutContext::all() {
            case.choices
                .push(Choice::click(Role::Button, context.label()));
        }
        result.push(case);
    }
    result.push(make(
        "operation_customize_discard",
        "operation_customize",
        // preferences.rs::draw_discard_changes_confirm receives this explicit Modal ID from its owner.
        || egui::Id::unique("operation_customize_discard_changes_confirm"),
        "操作カスタマイズの変更を破棄しますか？",
        discard,
    ));
    for case in &mut result {
        super::operation_controls::augment(case);
        case.representative = match case.name {
            "operation_customize_commands" => Some(super::command_rows::commands),
            "operation_customize_keyboard" => Some(super::command_rows::keyboard),
            _ => None,
        };
    }
    result
}
#[test]
fn dialog_stability_operation_customize_behavior() {
    super::super::run("operation_customize_behavior");
}
#[test]
fn dialog_stability_operation_customize_right_drag() {
    super::super::run("operation_customize_right_drag");
}
#[test]
fn dialog_stability_operation_customize_mouse_buttons() {
    super::super::run("operation_customize_mouse_buttons");
}
#[test]
fn dialog_stability_operation_customize_gamepad_device() {
    super::super::run("operation_customize_gamepad_device");
}
#[test]
fn dialog_stability_operation_customize_commands() {
    super::super::run("operation_customize_commands");
}
#[test]
fn dialog_stability_operation_customize_ring() {
    super::super::run("operation_customize_ring");
}
#[test]
fn dialog_stability_operation_customize_keyboard() {
    super::super::run("operation_customize_keyboard");
}
#[test]
fn dialog_stability_operation_customize_mouse_gesture() {
    super::super::run("operation_customize_mouse_gesture");
}
#[test]
fn dialog_stability_operation_customize_gamepad() {
    super::super::run("operation_customize_gamepad");
}
#[test]
fn dialog_stability_operation_customize_discard() {
    super::super::run("operation_customize_discard");
}

#[test]
fn dialog_stability_operation_customize_commands_large_hover() {
    super::super::run("operation_customize_commands_large_hover");
}

#[test]
fn dialog_stability_operation_customize_commands_large_actions() {
    super::super::run("operation_customize_commands_large_actions");
}

#[test]
fn dialog_stability_operation_customize_commands_small_idle() {
    super::super::run("operation_customize_commands_small_idle");
}

#[test]
fn dialog_stability_operation_customize_commands_small_hover() {
    super::super::run("operation_customize_commands_small_hover");
}

#[test]
fn dialog_stability_operation_customize_commands_small_actions() {
    super::super::run("operation_customize_commands_small_actions");
}

#[test]
fn dialog_stability_operation_customize_keyboard_large_hover() {
    super::super::run("operation_customize_keyboard_large_hover");
}

#[test]
fn dialog_stability_operation_customize_keyboard_large_actions() {
    super::super::run("operation_customize_keyboard_large_actions");
}

#[test]
fn dialog_stability_operation_customize_keyboard_small_idle() {
    super::super::run("operation_customize_keyboard_small_idle");
}

#[test]
fn dialog_stability_operation_customize_keyboard_small_hover() {
    super::super::run("operation_customize_keyboard_small_hover");
}

#[test]
fn dialog_stability_operation_customize_keyboard_small_actions() {
    super::super::run("operation_customize_keyboard_small_actions");
}

#[test]
fn dialog_stability_operation_customize_commands_large_survey() {
    super::super::run("operation_customize_commands_large_survey");
}

#[test]
fn dialog_stability_operation_customize_commands_small_survey() {
    super::super::run("operation_customize_commands_small_survey");
}

#[test]
fn dialog_stability_operation_customize_keyboard_large_survey() {
    super::super::run("operation_customize_keyboard_large_survey");
}

#[test]
fn dialog_stability_operation_customize_keyboard_small_survey() {
    super::super::run("operation_customize_keyboard_small_survey");
}
