use super::*;
use egui_kittest::kittest::Queryable;

#[test]
fn preferences_footer_ok_and_guidance_change_in_the_body_input_pass() {
    let mut app = crate::app::setup_app_for_test();
    let settings = app.settings.preferences_snapshot();
    app.install_headless_preferences_state(settings);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(700.0, 500.0))
        .build_ui_state(
            |ui, state: &mut (crate::app::AppTestEnvForTest, usize)| {
                let pref = state.0.pref_state.as_mut().unwrap();
                let footer = super::super::measured_footer::MeasuredFooter::new(ui, |ui| {
                    draw_preferences_footer(ui, pref, false, false)
                });
                let changed = ui.button("Toggle preparation in body").clicked();
                if changed {
                    if pref.creative_lut_import_rx.is_some() {
                        pref.creative_lut_import_rx = None;
                    } else {
                        let (_, rx) = std::sync::mpsc::channel();
                        pref.creative_lut_import_rx = Some(rx);
                    }
                    state.1 += 1;
                }
                footer.show(ui, |ui| draw_preferences_footer(ui, pref, false, false));
                if changed {
                    let enabled = ui
                        .ctx()
                        .data(|data| {
                            data.get_temp::<bool>(egui::Id::new("preferences_footer_ok_enabled"))
                        })
                        .unwrap();
                    assert_eq!(
                        enabled,
                        pref.creative_lut_import_rx.is_none(),
                        "visible OK must use the state produced in this very pass"
                    );
                }
            },
            (app, 0),
        );
    h.run_steps(3);
    for _ in 0..2 {
        h.get_by_label("Toggle preparation in body").click();
        h.run_steps(1);
        let blocked = h
            .state()
            .0
            .pref_state
            .as_ref()
            .unwrap()
            .creative_lut_import_rx
            .is_some();
        assert_eq!(
            h.query_by_label("LUTのコピー完了後に適用できます。")
                .is_some(),
            blocked
        );
    }
    assert_eq!(h.state().1, 2);
}

#[test]
fn operation_footer_capture_guidance_changes_in_the_body_input_pass() {
    let mut app = crate::app::setup_app_for_test();
    let settings = app.settings.preferences_snapshot();
    app.install_headless_preferences_state(settings);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(700.0, 500.0))
        .build_ui_state(
            |ui, state: &mut (crate::app::AppTestEnvForTest, usize)| {
                let pref = state.0.pref_state.as_mut().unwrap();
                let footer = super::super::measured_footer::MeasuredFooter::new(ui, |ui| {
                    draw_operation_customize_footer(ui, pref)
                });
                let changed = ui.button("Toggle capture in body").clicked();
                if changed {
                    pref.command_capture_slot = if pref.command_capture_slot.is_some() {
                        None
                    } else {
                        Some(0)
                    };
                    state.1 += 1;
                }
                footer.show(ui, |ui| draw_operation_customize_footer(ui, pref));
                if changed {
                    let waiting = ui
                        .ctx()
                        .data(|data| {
                            data.get_temp::<bool>(egui::Id::new("operation_footer_capture_waiting"))
                        })
                        .unwrap();
                    assert_eq!(waiting, pref.command_capture_slot.is_some());
                }
            },
            (app, 0),
        );
    h.run_steps(3);
    for _ in 0..2 {
        h.get_by_label("Toggle capture in body").click();
        h.run_steps(1);
        let waiting = h
            .state()
            .0
            .pref_state
            .as_ref()
            .unwrap()
            .command_capture_slot
            .is_some();
        assert_eq!(
            h.query_by_label("キー入力待ち中です。Esc で入力待ちだけをキャンセルできます。")
                .is_some(),
            waiting
        );
    }
    assert_eq!(h.state().1, 2);
}
