//! Assignment editor and recorder children; only the uncommitted draft is edited.
use super::*;
use crate::ui_dialogs::preferences::{
    OperationAssignmentEditor, OperationAssignmentTab, OperationAssignmentTarget,
    OperationMouseGestureRecorder,
};
fn title() -> String {
    format!(
        "操作割り当て編集: {}",
        crate::keymap::compact_key_action_label(crate::keymap::KeyAction::FsPageOverviewToggle)
    )
}
fn area() -> egui::Id {
    // pages.rs::draw_operation_assignment_editor_dialog has no explicit .id().
    super::super::window(&title())
}
fn editor(app: &mut App, tab: OperationAssignmentTab) {
    let mut state = PreferencesState::for_dialog_stability(&app.settings, PreferencesPage::General);
    state.operation_assignment_editor = Some(OperationAssignmentEditor {
        target: OperationAssignmentTarget::Key(crate::keymap::KeyAction::FsPageOverviewToggle),
        tab,
    });
    app.operation_customize_state = Some(Box::new(state));
    app.show_operation_customize = true;
}
fn keyboard(app: &mut App, _: &egui::Context) {
    editor(app, OperationAssignmentTab::Keyboard);
}
fn ring(app: &mut App, _: &egui::Context) {
    editor(app, OperationAssignmentTab::RingPad);
}
fn buttons(app: &mut App, _: &egui::Context) {
    editor(app, OperationAssignmentTab::MouseButtons);
}
fn gesture(app: &mut App, _: &egui::Context) {
    editor(app, OperationAssignmentTab::MouseGesture);
}
fn recorder(app: &mut App, _: &egui::Context) {
    let mut state = PreferencesState::for_dialog_stability(&app.settings, PreferencesPage::General);
    state.operation_mouse_gesture_recorder = Some(OperationMouseGestureRecorder {
        context: crate::ring_shortcut::RightDragContext::Grid,
        action: crate::ring_shortcut::RingActionId::None,
        replace_index: None,
        pattern: Vec::new(),
        points: Vec::new(),
        recording: false,
        error: None,
    });
    app.operation_customize_state = Some(Box::new(state));
    app.show_operation_customize = true;
}
pub(super) fn cases() -> Vec<Case> {
    let mut result = Vec::new();
    for (name, open, tab) in [
        (
            "operation_customize_assignment",
            keyboard as fn(&mut App, &egui::Context),
            0,
        ),
        ("operation_customize_assignment_ring", ring, 1),
        ("operation_customize_assignment_buttons", buttons, 2),
        ("operation_customize_assignment_gesture", gesture, 3),
    ] {
        // pages.rs::draw_operation_assignment_editor_body renders these body markers;
        // the title is not used as evidence that a particular editor tab was drawn.
        let marker = [
            "割り当て編集",
            "リング / X+方向",
            "マウスボタン",
            "マウスジェスチャ",
        ][tab];
        let mut case = make(name, "operation_customize", area, marker, open);
        case.ready = match tab {
            0 => keyboard_ready,
            1 => ring_ready,
            2 => buttons_ready,
            _ => gesture_ready,
        };
        // pages.rs:3990: changing tab replaces the child body; each has a separate case.
        for text in ["キー", "リング/パッド", "マウスボタン", "マウス"] {
            case.choices.push(Choice::skip(
                Role::Button,
                text,
                "Assignment tab has an independent child case",
            ));
        }
        if tab == 1 {
            // pages.rs:7242: these eight checkboxes assign draft slots only.
            for direction in crate::ring_shortcut::RingDirection::all() {
                case.choices
                    .push(Choice::click(Role::CheckBox, direction.label()));
            }
        }
        if tab == 2 {
            // pages.rs:7280-7296: physical button assignments edit only the draft.
            for text in ["戻るボタン", "進むボタン", "ホイールクリック"] {
                case.choices.push(Choice::click(Role::CheckBox, text));
            }
        }
        result.push(case);
    }
    // pages.rs:3702: no selection controls; right-button recording is never sent by this harness.
    result.push(make(
        "operation_customize_mouse_recorder",
        "operation_customize",
        // pages.rs::draw_mouse_gesture_recorder_dialog uses Window::new(title), without .id().
        || super::super::window("マウスジェスチャ追加: グリッド"),
        "記録:",
        recorder,
    ));
    result.last_mut().unwrap().ready = |app| {
        app.operation_customize_state
            .as_ref()
            .is_some_and(|state| state.operation_mouse_gesture_recorder.is_some())
    };
    result
}
fn ready(app: &App, tab: OperationAssignmentTab) -> bool {
    // pages.rs:3696 clears this owner only on Window close; editor buttons may
    // call close_assignment_editors. Neither closing action is pressed here.
    app.operation_customize_state
        .as_ref()
        .and_then(|state| state.operation_assignment_editor.as_ref())
        .is_some_and(|editor| editor.tab == tab)
}
fn keyboard_ready(app: &App) -> bool {
    ready(app, OperationAssignmentTab::Keyboard)
}
fn ring_ready(app: &App) -> bool {
    ready(app, OperationAssignmentTab::RingPad)
}
fn buttons_ready(app: &App) -> bool {
    ready(app, OperationAssignmentTab::MouseButtons)
}
fn gesture_ready(app: &App) -> bool {
    ready(app, OperationAssignmentTab::MouseGesture)
}
#[test]
fn dialog_stability_operation_customize_assignment() {
    super::super::run("operation_customize_assignment");
}
#[test]
fn dialog_stability_operation_customize_assignment_ring() {
    super::super::run("operation_customize_assignment_ring");
}
#[test]
fn dialog_stability_operation_customize_assignment_buttons() {
    super::super::run("operation_customize_assignment_buttons");
}
#[test]
fn dialog_stability_operation_customize_assignment_gesture() {
    super::super::run("operation_customize_assignment_gesture");
}
#[test]
fn dialog_stability_operation_customize_mouse_recorder() {
    super::super::run("operation_customize_mouse_recorder");
}
