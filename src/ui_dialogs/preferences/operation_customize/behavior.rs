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
    if ui
        .add_enabled(
            !state.operation_share_dirty(),
            egui::Button::new("共有ファイルの読み書き・比較"),
        )
        .on_disabled_hover_text("変更を OK で確定するか、キャンセルしてから開いてください")
        .clicked()
    {
        state.operation_view.share_requested = true;
    }
    if state.operation_share_dirty() {
        ui.label("変更を OK で確定するか、キャンセルしてから開いてください");
    }
    ui.separator();
    ui.heading("初期値");
    if ui.button("すべてのキーを既定に戻す").clicked() {
        state.settings.keymap.overrides.clear();
        operation_customize::close_edit(state);
    }
    if ui.button("操作の設定をすべて既定に戻す").clicked() {
        state.operation_view.reset_confirm = true;
    }
    ui.small("キー・ボタン・ジェスチャ・リング・動きの設定と追加した画面の設定を戻します。OKで確定します。");
    if state.operation_view.reset_confirm {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label("操作の設定をすべて既定に戻しますか。");
            ui.horizontal(|ui| {
                if ui.button("既定に戻す").clicked() {
                    crate::operation_customize_share::OperationCustomizeBundle::defaults()
                        .apply_to(&mut state.settings);
                    operation_customize::close_edit(state);
                    state.operation_view.reset_confirm = false;
                }
                if ui.button("やめる").clicked() {
                    state.operation_view.reset_confirm = false;
                }
            });
        });
    }
}
