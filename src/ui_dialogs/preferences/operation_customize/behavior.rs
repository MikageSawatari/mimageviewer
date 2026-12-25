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
    let id = ui.make_persistent_id("reset_assignment_screen");
    let mut screen = ui
        .ctx()
        .data_mut(|d| d.get_temp::<Screen>(id))
        .unwrap_or(Screen::Grid);
    ui.horizontal_wrapped(|ui| {
        ui.label("画面ごとに戻す:");
        let response = egui::ComboBox::from_id_salt(id)
            .selected_text(screen.label())
            .show_ui(ui, |ui| {
                for value in model::screens(state.assignment_screens) {
                    ui.selectable_value(&mut screen, value, value.label());
                }
            })
            .response;
        access(&response, "初期値へ戻す画面");
        response.on_hover_text("初期値へ戻す画面を選びます");
        ui.ctx().data_mut(|d| d.insert_temp(id, screen));
        let suffix = if screen.is_added() {
            "元の動作に戻す"
        } else {
            "既定に戻す"
        };
        for (label, kind) in [
            ("マウスのボタン 3 つを", route::AssignmentInput::MouseButton),
            ("リング 8 方向を", route::AssignmentInput::Ring),
            ("ジェスチャを全部", route::AssignmentInput::Gesture),
        ] {
            if ui
                .add_enabled(
                    !(screen.is_edit() && kind == route::AssignmentInput::Ring),
                    egui::Button::new(format!("{label}{suffix}")),
                )
                .on_disabled_hover_text("編集画面ではリングを使いません")
                .clicked()
            {
                close_edit(state);
                model::reset_screen(&mut state.settings.ring_shortcuts, screen, kind);
            }
        }
    });
    if ui.button("すべてのキーを既定に戻す").clicked() {
        state.settings.keymap.overrides.clear();
        operation_customize::close_edit(state);
    }
    if ui.button("操作の設定をすべて既定に戻す").clicked() {
        state.operation_view.reset_confirm = true;
    }
    ui.small("キー・ボタン・ジェスチャ・リング・動きの設定と追加した画面の設定を戻します。OKで確定します。");
}
