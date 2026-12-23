use super::*;
use egui_kittest::kittest::Queryable;

#[test]
fn footer_tab_order_visits_each_visible_button_once() {
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(600.0, 400.0))
        .build_ui_state(
            |ui, ids: &mut Vec<egui::Id>| {
                let draw = |ui: &mut egui::Ui| {
                    ui.horizontal(|ui| vec![ui.button("First").id, ui.button("キャンセル").id])
                        .inner
                };
                let footer = MeasuredFooter::new(ui, &draw);
                *ids = footer.show(ui, draw);
            },
            Vec::new(),
        );
    h.run_steps(3);
    h.get_by_label("First").focus();
    h.run_steps(1);
    for index in [1, 0, 1] {
        h.key_press(egui::Key::Tab);
        h.run_steps(1);
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(h.state()[index]));
    }
}

#[test]
fn nonwrapping_footer_width_reaches_parent_and_stays_stable_for_forty_passes() {
    let mut h = crate::test_ui::builder()
        .with_size(egui::vec2(1000.0, 600.0))
        .build_ui_state(
            |ui, widths: &mut Vec<f32>| {
                let window = egui::Window::new("Nonwrapping footer width")
                    .default_size(egui::vec2(160.0, 260.0))
                    .show(ui.ctx(), |ui| {
                        let draw = |ui: &mut egui::Ui| {
                            ui.horizontal(|ui| {
                                let _ = ui.add(
                                    egui::Button::new("A wide nonwrapping action")
                                        .min_size(egui::vec2(420.0, 24.0)),
                                );
                                let _ = ui.button("Cancel");
                            });
                        };
                        let footer = MeasuredFooter::new(ui, draw);
                        footer.show(ui, draw);
                        let (parent, _, actual, _) = ui
                            .ctx()
                            .data(|data| {
                                data.get_temp::<(egui::Rect, egui::Rect, egui::Rect, f32)>(
                                    egui::Id::unique("measured_footer_geometry"),
                                )
                            })
                            .unwrap();
                        assert!(
                            parent.right() + 1.0 >= actual.right(),
                            "the actual footer width must be published to its parent"
                        );
                    })
                    .unwrap();
                widths.push(window.response.rect.width());
            },
            Vec::new(),
        );
    for _ in 0..40 {
        super::tests::clear_geometry(&h.ctx);
        h.run_steps(1);
    }
    let widths = h.state();
    assert!(widths.len() >= 10);
    assert!(widths[8] >= 420.0);
    for width in &widths[8..] {
        assert!(
            (width - widths[8]).abs() <= 1.0,
            "width must settle: {widths:?}"
        );
    }
}
