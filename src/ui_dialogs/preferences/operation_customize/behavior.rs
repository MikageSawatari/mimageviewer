use super::*;
pub fn draw(ui: &mut egui::Ui, state: &mut PreferencesState) {
    ui.heading("動作の案内");
    controls::page_operation_behavior(ui, state);
    ui.separator();
    ui.heading("右ドラッグと右クリック");
    controls::page_right_drag_modes(ui, state);
    ui.separator();
    ui.heading("左クリックと動画のホイール");
    // The assignment rows have moved to the two assignment views.
    controls::page_mouse_buttons(ui, state);
    ui.separator();
    ui.heading("ゲームパッド");
    controls::page_gamepad_device(ui, state);
    ui.separator();
    ui.heading("共有ファイル");
    if ui.button("共有ファイルの読み書き・比較").clicked() {
        state.operation_view.share_requested = true;
    }
    ui.separator();
    ui.heading("初期値");
    if ui.button("すべてのキーを既定に戻す").clicked() {
        state.settings.keymap.overrides.clear();
        state.command_edit_loaded_for = None;
    }
    if ui.button("操作の設定をすべて既定に戻す").clicked() {
        crate::operation_customize_share::OperationCustomizeBundle::defaults()
            .apply_to(&mut state.settings);
        state.command_edit_loaded_for = None;
    }
}
