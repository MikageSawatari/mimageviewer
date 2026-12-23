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
            state.command_capture_slot = Some(0);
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
