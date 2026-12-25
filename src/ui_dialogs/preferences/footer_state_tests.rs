use super::*;
use egui_kittest::kittest::Queryable;

// Enabled only by these tests. The mutation occurs inside the real Window's
// body, between its measurement and visible footer; it cannot affect production.
pub(super) fn body_input(ui: &mut egui::Ui, state: &mut PreferencesState, operation: bool) {
    if !ui
        .ctx()
        .data(|d| d.get_temp::<bool>(egui::Id::unique("test_footer_body_input")))
        .unwrap_or(false)
    {
        return;
    }
    if ui.button("Change state in body").clicked() {
        if operation {
            state.operation_edit = operation_customize::OperationEdit::InputCapture;
        } else {
            let (_, rx) = std::sync::mpsc::channel();
            state.creative_lut_import_rx = Some(rx);
        }
        ui.ctx()
            .data_mut(|d| d.insert_temp(egui::Id::unique("test_footer_body_changed"), true));
    }
}

fn actual_window_body_change(operation: bool) {
    let mut app = crate::app::setup_app_for_test();
    if operation {
        app.show_operation_customize = true;
    } else {
        let settings = app.settings.preferences_snapshot();
        app.install_headless_preferences_state(settings);
        app.show_preferences = true;
    }
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093.0, 850.0))
        .build_ui_state(
            move |ui, state: &mut (crate::app::AppTestEnvForTest, usize)| {
                ui.ctx().data_mut(|d| {
                    d.insert_temp(egui::Id::unique("test_footer_body_input"), true);
                    d.insert_temp(egui::Id::unique("test_footer_body_changed"), false);
                });
                if operation {
                    state.0.show_operation_customize_dialog(ui.ctx());
                } else {
                    state.0.show_preferences_dialog(ui.ctx());
                }
                if ui
                    .ctx()
                    .data(|d| d.get_temp::<bool>(egui::Id::unique("test_footer_body_changed")))
                    .unwrap()
                {
                    state.1 += 1;
                    if operation {
                        assert!(
                            ui.ctx()
                                .data(|d| d.get_temp::<bool>(egui::Id::unique(
                                    "operation_footer_capture_waiting"
                                )))
                                .unwrap()
                        );
                    } else {
                        assert!(
                            !ui.ctx()
                                .data(|d| d.get_temp::<bool>(egui::Id::unique(
                                    "preferences_footer_ok_enabled"
                                )))
                                .unwrap()
                        );
                    }
                }
            },
            (app, 0),
        );
    h.run_steps(4);
    h.get_by_label("Change state in body").click();
    h.run_steps(1);
    assert!(h.state().1 >= 1);
}

#[test]
fn preferences_footer_changes_in_body_pass_through_real_window() {
    actual_window_body_change(false);
}

#[test]
fn operation_footer_changes_in_body_pass_through_real_window() {
    actual_window_body_change(true);
}

#[test]
fn operation_footer_measurement_is_read_only_and_reset_click_is_delivered_once() {
    use crate::keymap::{Chord, KeyAction, KeyName};
    use operation_customize::{OperationCustomizeTab, model::Input};
    let mut state = PreferencesState::for_commit(
        &Settings::default(),
        #[cfg(windows)]
        &[],
    );
    state.operation_tab = OperationCustomizeTab::Input;
    state.operation_view.input = Input::Keyboard;
    state.operation_view.key_input = "F24".into();
    state
        .settings
        .keymap
        .set_override_chords(KeyAction::GridCopyFiles, vec![Chord::key(KeyName::F24)]);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093.0, 614.0))
        .build_ui_state(
            |ui, (state, clicks): &mut (PreferencesState, usize)| {
                let before = (
                    state.settings.keymap.clone(),
                    state.settings.ring_shortcuts.clone(),
                );
                let measured = super::super::measured_footer::MeasuredFooter::new(ui, |ui| {
                    let intent = draw_operation_customize_footer(ui, state);
                    assert_eq!(intent, (false, false, false), "measurement accepted input");
                });
                assert_eq!(before.0, state.settings.keymap);
                assert_eq!(before.1, state.settings.ring_shortcuts);
                let intent = measured.show(ui, |ui| draw_operation_customize_footer(ui, state));
                if intent.2 {
                    *clicks += 1;
                }
                operation_customize::apply_footer_intent(state, intent.2);
            },
            (state, 0),
        );
    h.run();
    assert_eq!(
        h.query_all_by_label("このキーをすべての画面で既定に戻す")
            .count(),
        1
    );
    assert_eq!(h.state().1, 0);
    h.get_by_label("このキーをすべての画面で既定に戻す").click();
    h.run();
    h.run_steps(3);
    assert_eq!(h.state().1, 1);
    assert_eq!(
        h.state()
            .0
            .settings
            .keymap
            .override_chord_labels(KeyAction::GridCopyFiles),
        Some(Vec::<String>::new())
    );
    assert!(
        !crate::keymap::Keymap::from_settings(&h.state().0.settings.keymap)
            .effective_chords(KeyAction::GridCopyFiles)
            .contains(&Chord::key(KeyName::F24))
    );
    assert!(
        h.state()
            .0
            .command_edit_error
            .as_ref()
            .unwrap()
            .contains("はキーが無くなります")
    );
}

#[test]
fn operation_footer_keeps_geometry_through_capture_cancel_errors_and_completion_at_all_sizes() {
    use crate::keymap::KeyAction;
    use operation_customize::{
        OperationCustomizeTab, controls::OperationOverviewTarget, model::Input,
    };
    for size in [egui::vec2(1600.0, 900.0), egui::vec2(1093.0, 614.0)] {
        for scale in [1.0, 1.5, 2.0] {
            for tab in [
                OperationCustomizeTab::Commands,
                OperationCustomizeTab::Input,
            ] {
                let mut app = crate::app::setup_app_for_test();
                app.show_operation_customize = true;
                let mut h = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(size)
                    .with_pixels_per_point(scale)
                    .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
                h.run();
                let s = h.state_mut().operation_customize_state.as_mut().unwrap();
                s.operation_tab = tab;
                s.operation_view.input = Input::Keyboard;
                s.operation_view.key_input = "F24".into();
                let target = OperationOverviewTarget::Key(KeyAction::GridCopyFiles);
                s.operation_view.selected = Some(target.clone());
                operation_customize::by_operation::select_targets(s, &target);
                operation_customize::open_key_edit(s, KeyAction::GridCopyFiles);
                h.run();
                let window = h
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
                    .unwrap();
                let buttons = ["  OK  ", "キャンセル"];
                let rects = buttons.map(|name| h.get_by_label(name).rect());
                let reset = (tab == OperationCustomizeTab::Input)
                    .then(|| h.get_by_label("このキーをすべての画面で既定に戻す").rect());
                macro_rules! stable {
                    () => {{
                        // Inspect the first pass after the transition as well as settled frames.
                        h.run_steps(1);
                        let (_, reserved, painted, _) = h.ctx.data(|d| d.get_temp::<(egui::Rect, egui::Rect, egui::Rect, f32)>(egui::Id::unique("measured_footer_geometry"))).unwrap();
                        assert_eq!(reserved.height(), painted.height(), "{size:?}/{scale}/{tab:?}");
                        assert_eq!(h.ctx.memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2"))).unwrap(), window);
                        for (name, rect) in buttons.iter().zip(rects) { assert_eq!(h.get_by_label(name).rect(), rect); }
                        if let Some(reset) = reset { assert_eq!(h.get_by_label("このキーをすべての画面で既定に戻す").rect(), reset); }
                        h.run();
                        assert_eq!(h.ctx.memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2"))).unwrap(), window);
                    }};
                }
                h.state_mut()
                    .operation_customize_state
                    .as_mut()
                    .unwrap()
                    .key_edit_mut()
                    .capture = Some(0);
                stable!();
                h.key_press(egui::Key::Escape);
                stable!();
                let s = h.state().operation_customize_state.as_ref().unwrap();
                assert_eq!(s.command_edit_error, None);
                assert_eq!(
                    s.command_edit_notice.as_deref(),
                    Some("キー入力待ちをキャンセルしました。")
                );
                assert!(!s.operation_edit.capturing());
                h.state_mut()
                    .operation_customize_state
                    .as_mut()
                    .unwrap()
                    .command_edit_error = Some("キーの指定が正しくありません。".into());
                stable!();
                assert!(
                    h.query_by_label("キーの変更について本文の通知を確認してください")
                        .is_none()
                );
                h.state_mut()
                    .operation_customize_state
                    .as_mut()
                    .unwrap()
                    .command_edit_error = None;
                stable!();
                h.state_mut()
                    .operation_customize_state
                    .as_mut()
                    .unwrap()
                    .key_edit_mut()
                    .capture = Some(0);
                stable!();
                h.key_press(egui::Key::F13);
                stable!();
                assert_eq!(
                    h.state()
                        .operation_customize_state
                        .as_ref()
                        .unwrap()
                        .key_edit()
                        .inputs[0],
                    "F13"
                );
                h.state_mut()
                    .operation_customize_state
                    .as_mut()
                    .unwrap()
                    .key_edit_mut()
                    .capture = Some(0);
                stable!();
                h.key_press(egui::Key::Insert);
                stable!();
                assert!(
                    h.state()
                        .operation_customize_state
                        .as_ref()
                        .unwrap()
                        .command_edit_error
                        .as_deref()
                        .unwrap()
                        .contains("このキーは割り当て対象外です")
                );
                h.state_mut()
                    .operation_customize_state
                    .as_mut()
                    .unwrap()
                    .command_edit_error = None;
                stable!();
            }
        }
    }
}

#[test]
fn operation_input_capture_cancel_is_a_visible_notice_and_rejection_remains_an_error() {
    let mut app = crate::app::setup_app_for_test();
    app.show_operation_customize = true;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1600.0, 900.0))
        .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
    h.run();
    let s = h.state_mut().operation_customize_state.as_mut().unwrap();
    s.operation_tab = operation_customize::OperationCustomizeTab::Input;
    s.operation_view.input = operation_customize::model::Input::Keyboard;
    s.operation_edit = operation_customize::OperationEdit::InputCapture;
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    let s = h.state().operation_customize_state.as_ref().unwrap();
    assert_eq!(s.command_edit_error, None);
    assert_eq!(
        s.command_edit_notice.as_deref(),
        Some("キー入力待ちをキャンセルしました。")
    );
    h.get_by_label("キー入力待ちをキャンセルしました。");
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .operation_edit = operation_customize::OperationEdit::InputCapture;
    h.run();
    h.key_press(egui::Key::Insert);
    h.run();
    let s = h.state().operation_customize_state.as_ref().unwrap();
    assert!(
        s.command_edit_error
            .as_deref()
            .unwrap()
            .contains("このキーは割り当て対象外です")
    );
    assert!(s.command_edit_notice.is_none());
}
