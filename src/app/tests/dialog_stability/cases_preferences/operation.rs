//! Windows of the operation dialog other than its body.
//! The body scenes of the redesigned dialog are added by the §1.1249 owner.
use super::*;
fn discard(app: &mut App, _: &egui::Context) {
    app.operation_customize_state = Some(Box::new(PreferencesState::for_dialog_stability(
        &app.settings,
        PreferencesPage::General,
    )));
    app.show_operation_customize = true;
    app.show_operation_customize_discard_confirm = true;
}
pub(super) fn cases() -> Vec<Case> {
    vec![make(
        "operation_customize_discard",
        "operation_customize",
        // preferences.rs::draw_discard_changes_confirm receives this explicit Modal ID from its owner.
        || egui::Id::unique("operation_customize_discard_changes_confirm"),
        "操作カスタマイズの変更を破棄しますか？",
        discard,
    )]
}
#[test]
fn dialog_stability_operation_customize_discard() {
    super::super::run("operation_customize_discard");
}
