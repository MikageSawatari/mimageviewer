use super::*;
use egui_kittest::kittest::Queryable;

fn assert_actual_body(ctx: &egui::Context) {
    let (_, footer, _, _) = ctx
        .data(|data| {
            data.get_temp::<(egui::Rect, egui::Rect, egui::Rect, f32)>(egui::Id::new(
                "measured_footer_geometry",
            ))
        })
        .unwrap();
    let bodies = ctx
        .data(|data| data.get_temp::<Vec<egui::Rect>>(egui::Id::new("measured_footer_bodies")))
        .unwrap();
    assert!(!bodies.is_empty());
    for body in bodies {
        assert!(
            body.bottom() <= footer.top() + 1.0,
            "actual scroll viewport {body:?} overlaps footer {footer:?}"
        );
    }
    assert!(ctx.content_rect().expand(1.0).contains_rect(footer));
}

#[test]
fn actual_windows_keep_body_disjoint_after_vertical_pointer_resize() {
    for size in [egui::vec2(1093.0, 614.0), egui::vec2(546.5, 307.0)] {
        for target in 0..3 {
            let mut app = crate::app::setup_app_for_test();
            match target {
                0 => {
                    let settings = app.settings.preferences_snapshot();
                    app.install_headless_preferences_state(settings);
                    app.show_preferences = true;
                }
                1 => app.show_operation_customize = true,
                _ => {
                    let definition = crate::settings::SmartFolderDefinition::new("Registered");
                    let id = definition.id;
                    app.settings.smart_folders.push(definition);
                    app.open_smart_folder_manager(Some(id));
                }
            }
            let id = if target == 1 {
                egui::Id::unique("operation_customize_dialog_v2")
            } else {
                let title = egui::Atoms::new(if target == 0 {
                    "環境設定"
                } else {
                    "スマートフォルダ"
                });
                egui::Id::unique(title.text())
            };
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .build_ui_state(
                    move |ui, app: &mut crate::app::AppTestEnvForTest| match target {
                        0 => app.show_preferences_dialog(ui.ctx()),
                        1 => app.show_operation_customize_dialog(ui.ctx()),
                        _ => app.show_smart_folder_editor_dialog(ui.ctx()),
                    },
                    app,
                );
            h.run_steps(8);
            let window = h.ctx.memory(|m| m.area_rect(id)).unwrap();
            let grip = window.max - egui::vec2(4.0, 4.0);
            h.hover_at(grip);
            h.drag_at(grip);
            h.run_steps(1);
            let end = grip - egui::vec2(0.0, 180.0);
            h.hover_at(end);
            h.run_steps(2);
            h.drop_at(end);
            h.run_steps(4);
            assert_actual_body(&h.ctx);
            if target < 2 {
                h.get_by_label("  OK  ").focus();
                h.run_steps(1);
                h.key_press(egui::Key::Tab);
                h.run_steps(1);
                assert!(h.get_by_label("?????").is_focused());
            }
            let after = h.ctx.memory(|m| m.area_rect(id)).unwrap();
            assert!(after.height() <= window.height() + 1.0);
            if size.y > 400.0 {
                assert!(
                    after.height() < window.height() - 8.0,
                    "pointer must actually resize the window: {window:?} -> {after:?}"
                );
            }
        }
    }
}

#[test]
fn footer_tab_order_visits_each_visible_button_once() {
    let mut h = crate::test_ui::builder()
        .with_size(egui::vec2(600.0, 400.0))
        .build_ui_state(
            |ui, ids: &mut Vec<egui::Id>| {
                let draw = |ui: &mut egui::Ui| {
                    ui.horizontal(|ui| vec![ui.button("First").id, ui.button("Second").id])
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
fn body_minimum_is_kept_on_large_screens_and_capped_on_short_screens() {
    for screen_height in [700.0, 160.0] {
        let mut h = crate::test_ui::builder()
            .with_size(egui::vec2(800.0, screen_height))
            .build_ui_state(
                |ui, height: &mut f32| {
                    egui::Window::new("Minimum body")
                        .default_height(80.0)
                        .show(ui.ctx(), |ui| {
                            let draw = |ui: &mut egui::Ui| {
                                let _ = ui.button("Close");
                            };
                            let footer = MeasuredFooter::new(ui, draw);
                            *height = footer.body_height_at_least(ui, 200.0);
                            MeasuredFooter::column(ui, "body", *height, |ui| {
                                for _ in 0..50 {
                                    ui.label("Body");
                                }
                            });
                            footer.show(ui, draw);
                        });
                },
                0.0,
            );
        h.run_steps(8);
        if screen_height > 400.0 {
            assert!(*h.state() >= 199.0);
        } else {
            assert!(*h.state() < 160.0);
        }
        assert_actual_body(&h.ctx);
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
                                    egui::Id::new("measured_footer_geometry"),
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
    h.run_steps(40);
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
