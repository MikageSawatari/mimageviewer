//! The gesture recorder window; only the uncommitted draft is edited.
use super::*;
use crate::ui_dialogs::preferences::OperationMouseGestureRecorder;
use crate::ui_dialogs::preferences::operation_customize::GestureDestination;
fn recorder(app: &mut App, _: &egui::Context) {
    let mut state = PreferencesState::for_dialog_stability(&app.settings, PreferencesPage::General);
    state
        .operation_edit
        .set_recorder(Some(OperationMouseGestureRecorder {
            destination: GestureDestination::Legacy(crate::ring_shortcut::RightDragContext::Grid),
            replace_index: None,
            pattern: Vec::new(),
            points: Vec::new(),
            recording: false,
            error: None,
        }));
    app.operation_customize_state = Some(Box::new(state));
    app.show_operation_customize = true;
}
pub(super) fn cases() -> Vec<Case> {
    // No selection controls; right-button recording is never sent by this harness.
    let mut case = make(
        "operation_customize_mouse_recorder",
        "operation_customize",
        // operation_customize/controls.rs::draw_mouse_gesture_recorder_dialog uses this explicit ID.
        || egui::Id::unique("operation_gesture_recorder"),
        "記録:",
        recorder,
    );
    case.ready = |app| {
        app.operation_customize_state
            .as_ref()
            .is_some_and(|state| state.operation_edit.recorder().is_some())
    };
    vec![case]
}
#[test]
fn dialog_stability_operation_customize_mouse_recorder() {
    super::super::run("operation_customize_mouse_recorder");
}
