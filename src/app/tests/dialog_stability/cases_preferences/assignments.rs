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
    egui::Id::unique(title())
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
        let mut case = make(name, "operation_customize", area, leak(title()), open);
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
        || egui::Id::unique("マウスジェスチャ追加: グリッド"),
        "未記録",
        recorder,
    ));
    result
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
