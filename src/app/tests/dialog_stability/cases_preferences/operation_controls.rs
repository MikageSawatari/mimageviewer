//! Exact declarations from operation page helpers; all mutations remain in the draft.
use super::*;
use crate::ring_shortcut::{
    RightDragContext, RightDragMode, RingActionId, RingDirection, RingShortcutContext,
    ViewerShortRightClickAction,
};
fn values(label: &'static str, items: Vec<&'static str>) -> Choice {
    Choice::combo(label, Box::leak(items.into_boxed_slice()))
}
pub(super) fn augment(case: &mut Case) {
    if matches!(
        case.name,
        "operation_customize_behavior"
            | "operation_customize_right_drag"
            | "operation_customize_mouse_buttons"
            | "operation_customize_gamepad_device"
    ) {
        // Main Gamepad tab precedes the identically named settings subtab.
        let mut first = true;
        for choice in &mut case.choices {
            if choice.role == Role::Button && choice.text == "ゲームパッド" {
                if first {
                    first = false;
                } else {
                    choice.occurrence = 1;
                }
            }
        }
    }
    match case.name {
        "operation_customize_right_drag" => {
            // pages.rs:6820/6863: typed draft mappings; never sends a real mouse event.
            for &context in RightDragContext::all() {
                let mut items = vec![
                    RightDragMode::Disabled.label(),
                    RightDragMode::MouseGesture.label(),
                ];
                if context != RightDragContext::EditMode {
                    items.push(RightDragMode::RingShortcut.label());
                }
                case.choices.push(values(
                    leak(format!("{} / 右ドラッグ", context.label())),
                    items,
                ));
                if matches!(
                    context,
                    RightDragContext::ImageFullscreen | RightDragContext::VideoFullscreen
                ) {
                    case.choices.push(values(
                        leak(format!("{} / 右クリック短押し", context.label())),
                        vec![
                            ViewerShortRightClickAction::CloseFullscreen.label(),
                            ViewerShortRightClickAction::None.label(),
                            ViewerShortRightClickAction::ContextMenu.label(),
                        ],
                    ));
                }
            }
        }
        "operation_customize_mouse_buttons" => {
            // pages.rs:2829: wheel mode is edited without executing it.
            case.choices.push(values(
                "動画・音声の通常ホイール",
                crate::ring_shortcut::VideoNormalWheelActionId::available()
                    .iter()
                    .take(8)
                    .map(|v| v.label())
                    .collect(),
            ));
            case.choices.push(values(
                "シークバーの上のホイール",
                crate::ui_dialogs::preferences::SEEKBAR_WHEEL_DIRECTION_CHOICES
                    .iter()
                    .map(|(_, label)| *label)
                    .collect(),
            ));
        }
        "operation_customize_commands" | "operation_customize_keyboard" => {
            // preferences.rs:5412: command context filter is local UI state.
            case.choices.push(values(
                "場所:",
                vec![
                    crate::keymap::KeyContext::Global.description(),
                    crate::keymap::KeyContext::Grid.description(),
                    "すべて",
                ],
            ));
            // pages.rs:2920: filters a pure cached command list.
            case.choices
                .push(Choice::click(Role::CheckBox, "割り当てのある操作だけ"));
            if case.name == "operation_customize_keyboard" {
                // pages.rs:4408: these modifiers affect the diagram, never native key state.
                for text in ["Ctrl", "Shift", "Alt"] {
                    case.choices.push(Choice::click(Role::CheckBox, text));
                }
                // pages.rs:5266 opens the independently measured assignment child.
                for occurrence in 0..crate::keymap::KeyAction::all().len() {
                    for text in ["編集", "選択中"] {
                        let mut choice = Choice::skip(
                            Role::Button,
                            text,
                            "Opens the independent assignment child case",
                        );
                        choice.occurrence = occurrence;
                        case.choices.push(choice);
                    }
                }
            }
        }
        "operation_customize_ring" | "operation_customize_gamepad" => {
            // Context selectors are clicked here; each context's pickers have a separate case.
            for direction in RingDirection::all() {
                case.choices.push(Choice::skip(
                    Role::ComboBox,
                    direction.label(),
                    "Picker has a dedicated context case",
                ));
            }
        }
        _ => {}
    }
}
fn open(app: &mut App, gamepad: bool, context: RingShortcutContext) {
    let mut state = PreferencesState::for_dialog_stability(&app.settings, PreferencesPage::General);
    state.operation_tab = if gamepad {
        OperationCustomizeTab::Gamepad
    } else {
        OperationCustomizeTab::RingShortcut
    };
    state.operation_ring_context = context;
    state.operation_gamepad_context = context;
    app.operation_customize_state = Some(Box::new(state));
    app.show_operation_customize = true;
}
macro_rules! contexts {
    ($($open:ident, $test:ident, $name:literal, $gamepad:literal, $context:ident);* $(;)?) => {
        $(fn $open(app: &mut App, _: &egui::Context) { open(app, $gamepad, RingShortcutContext::$context); }
        #[test] fn $test() { super::super::run($name); })*
        pub(super) fn cases() -> Vec<Case> { vec![$({
            // preferences.rs::show_operation_customize_dialog explicitly sets .id("operation_customize_dialog_v2").
            let mut case = make($name, "operation_customize", || egui::Id::unique("operation_customize_dialog_v2"), "操作カスタマイズ", $open);
            case.choices = super::operation::tabs();
            for context in RingShortcutContext::all() { case.choices.push(Choice::skip(Role::Button, context.label(), "Context selector has base-page click coverage")); }
            let context = RingShortcutContext::$context;
            // pages.rs:7816: choosing an action only updates the draft slot.
            let sample: Vec<_> = RingActionId::available_for_context(context).iter().take(2).map(|v| v.label_for_context(context)).collect();
            for direction in RingDirection::all() { case.choices.push(values(direction.label(), sample.clone())); }
            case
        }),*] }
    }
}
contexts! {
    ring_grid, dialog_stability_operation_ring_grid, "operation_ring_grid", false, Grid;
    ring_image, dialog_stability_operation_ring_image, "operation_ring_image", false, ImageFullscreen;
    ring_video, dialog_stability_operation_ring_video, "operation_ring_video", false, VideoFullscreen;
    pad_grid, dialog_stability_operation_pad_grid, "operation_pad_grid", true, Grid;
    pad_image, dialog_stability_operation_pad_image, "operation_pad_image", true, ImageFullscreen;
    pad_video, dialog_stability_operation_pad_video, "operation_pad_video", true, VideoFullscreen;
}
