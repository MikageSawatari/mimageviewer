use eframe::egui;

/// A footer measured at the real content width. Renderers must only draw widgets
/// and return an intent; execute that intent after `show`, never while measuring.
pub(crate) struct MeasuredFooter {
    height: f32,
}

impl MeasuredFooter {
    pub(crate) fn new<R>(ui: &mut egui::Ui, draw: impl FnOnce(&mut egui::Ui) -> R) -> Self {
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(
                egui::Id::unique("measured_footer_bodies"),
                Vec::<egui::Rect>::new(),
            )
        });
        let mut measure = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("footer_measure")
                .max_rect(ui.available_rect_before_wrap())
                .layout(egui::Layout::top_down(egui::Align::Min))
                .invisible()
                .sizing_pass(),
        );
        let _ = draw(&mut measure);
        let ppp = ui.ctx().pixels_per_point();
        Self {
            height: (measure.min_rect().height() * ppp).ceil() / ppp,
        }
    }

    #[cfg(test)]
    pub(crate) fn body_height(&self, ui: &egui::Ui) -> f32 {
        self.body_height_at_least(ui, 0.0)
    }

    pub(crate) fn body_height_at_least(&self, ui: &egui::Ui, minimum: f32) -> f32 {
        let ppp = ui.ctx().pixels_per_point();
        (((ui.available_height() - ui.spacing().item_spacing.y - self.height) * ppp).floor() / ppp)
            .max(minimum)
    }

    /// Observe the occupied body without introducing another UI or changing layout.
    pub(crate) fn observe<R>(
        ui: &mut egui::Ui,
        draw: impl FnOnce(&mut egui::Ui) -> egui::scroll_area::ScrollAreaOutput<R>,
    ) -> egui::scroll_area::ScrollAreaOutput<R> {
        let output = draw(ui);
        Self::record_body_end(ui);
        output
    }

    pub(crate) fn record_body_end(ui: &egui::Ui) {
        let mut occupied = ui.min_rect();
        occupied.max.y = ui.cursor().top() - ui.spacing().item_spacing.y;
        Self::record_body(ui, occupied);
    }

    pub(crate) fn record_body(ui: &egui::Ui, rect: egui::Rect) {
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            let id = egui::Id::unique("measured_footer_bodies");
            let mut bodies = data.get_temp::<Vec<egui::Rect>>(id).unwrap_or_default();
            bodies.push(rect);
            data.insert_temp(id, bodies);
        });
        #[cfg(not(test))]
        let _ = (ui, rect);
    }

    pub(crate) fn show<R>(self, ui: &mut egui::Ui, draw: impl FnOnce(&mut egui::Ui) -> R) -> R {
        #[cfg(test)]
        let body_bottom = ui.ctx().data(|data| {
            data.get_temp::<Vec<egui::Rect>>(egui::Id::unique("measured_footer_bodies"))
                .unwrap_or_default()
                .iter()
                .map(|rect| rect.bottom())
                .fold(f32::NEG_INFINITY, f32::max)
        });
        let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), self.height));
        let mut footer = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("footer_visible")
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        let result = draw(&mut footer);
        ui.expand_to_include_rect(footer.min_rect());
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(
                egui::Id::unique("measured_footer_geometry"),
                (ui.min_rect(), rect, footer.min_rect(), body_bottom),
            );
        });
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    pub(super) fn clear_geometry(ctx: &egui::Context) {
        ctx.data_mut(|data| {
            data.remove::<Vec<egui::Rect>>(egui::Id::unique("measured_footer_bodies"));
            data.remove::<(egui::Rect, egui::Rect, egui::Rect, f32)>(egui::Id::unique(
                "measured_footer_geometry",
            ));
        });
    }

    fn assert_geometry(ctx: &egui::Context, settled: &mut Option<egui::Rect>, pass: usize) {
        let (parent, reserved, painted, body_bottom) = ctx
            .data(|data| {
                data.get_temp::<(egui::Rect, egui::Rect, egui::Rect, f32)>(egui::Id::unique(
                    "measured_footer_geometry",
                ))
            })
            .expect("production footer must render");
        let bodies = ctx
            .data(|d| d.get_temp::<Vec<egui::Rect>>(egui::Id::unique("measured_footer_bodies")))
            .expect("body observation missing");
        assert!(
            !bodies.is_empty(),
            "every target must record its actual body"
        );
        assert!(
            body_bottom.is_finite(),
            "no viewport may silently pass with -infinity"
        );
        assert!(parent.expand(1.0).contains_rect(reserved));
        assert!(
            ctx.content_rect().expand(1.0).contains_rect(reserved),
            "footer outside screen: {reserved:?}"
        );
        assert!(body_bottom <= reserved.top() + 1.0, "body overlaps footer");
        assert!(reserved.expand(1.0).contains_rect(painted));
        if pass == 8 {
            *settled = Some(parent);
        }
        if let Some(initial) = settled {
            assert!(
                (parent.height() - initial.height()).abs() <= 1.0,
                "pass={pass}"
            );
        }
    }

    #[test]
    fn target_dialogs_keep_measured_footer_stable_for_forty_passes() {
        let renderers: &[fn(&egui::Context)] = &[
            super::super::asr_addon::draw_footer_regression_fixture,
            super::super::depth_addon::draw_footer_regression_fixture,
            super::super::editing_addon::draw_footer_regression_fixture,
            super::super::hq_model_addon::draw_footer_regression_fixture,
            super::super::mangajanai_addon::draw_footer_regression_fixture,
            super::super::sana_colorize_addon::draw_footer_regression_fixture,
            super::super::tagger_addon::draw_footer_regression_fixture,
            #[cfg(windows)]
            super::super::vlm_addon::draw_footer_regression_fixture,
            super::super::user_upscale_models::draw_footer_regression_fixture,
            super::super::ref_board::draw_footer_regression_fixture,
            |ctx| crate::ui_image_folder_zip::draw_snapshot(ctx, "confirm"),
        ];
        for draw in renderers.iter().copied() {
            for scale in [1.0] {
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(1093.0, 614.0))
                    .build_ui(move |ui| {
                        ui.ctx().set_pixels_per_point(scale);
                        draw(ui.ctx());
                    });
                let mut settled = None;
                for pass in 0..40 {
                    clear_geometry(&harness.ctx);
                    harness.run_steps(1);
                    assert_geometry(&harness.ctx, &mut settled, pass);
                }
            }
        }
    }

    #[test]
    fn preferences_operations_smart_folder_and_board_settings_forty_passes() {
        for size in [egui::vec2(1093.0, 614.0)] {
            for target in 0..4 {
                let mut app = crate::app::setup_app_for_test();
                match target {
                    0 => {
                        let settings = app.settings.preferences_snapshot();
                        app.install_headless_preferences_state(settings);
                        app.show_preferences = true;
                    }
                    1 => app.show_operation_customize = true,
                    2 => app.open_smart_folder_manager(None),
                    _ => app.open_ref_board_settings(),
                }
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(size)
                    .build_ui_state(
                        move |ui, app: &mut crate::app::AppTestEnvForTest| match target {
                            0 => app.show_preferences_dialog(ui.ctx()),
                            1 => app.show_operation_customize_dialog(ui.ctx()),
                            2 => app.show_smart_folder_editor_dialog(ui.ctx()),
                            _ => app.show_ref_board_settings(ui.ctx()),
                        },
                        app,
                    );
                let mut settled = None;
                for pass in 0..40 {
                    clear_geometry(&harness.ctx);
                    harness.run_steps(1);
                    assert_geometry(&harness.ctx, &mut settled, pass);
                }
            }
        }
    }

    #[test]
    fn measured_footer_width_scale_forty_passes_and_single_activation() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for width in [220.0, 360.0, 720.0] {
                let mut harness = crate::test_ui::builder()
                    .with_size(egui::vec2(1000.0, 750.0))
                    .build_ui_state(
                        move |ui, clicks: &mut usize| {
                            ui.ctx().set_pixels_per_point(scale);
                            egui::Window::new("Measured footer regression")
                                .default_size(egui::vec2(width, 400.0))
                                .show(ui.ctx(), |ui| {
                                    let draw = |ui: &mut egui::Ui| {
                                        ui.separator();
                                        ui.label("A wrapping validation message that occupies several lines in a narrow window.");
                                        ui.horizontal_wrapped(|ui| {
                                            let clicked = ui.button("Accept changes").clicked();
                                            let _ = ui.button("Cancel changes");
                                            clicked
                                        }).inner
                                    };
                                    let focus = ui.ctx().memory(|memory| memory.focused());
                                    let events = ui.input(|input| input.events.clone());
                                    let footer = MeasuredFooter::new(ui, |ui| {
                                        let clicked = draw(ui);
                                        assert!(!clicked, "measurement cannot activate a control");
                                    });
                                    assert_eq!(focus, ui.ctx().memory(|memory| memory.focused()));
                                    assert_eq!(events, ui.input(|input| input.events.clone()));
                                    egui::ScrollArea::vertical()
                                        .auto_shrink([false, false])
                                        .max_height(footer.body_height(ui))
                                        .show(ui, |ui| {
                                            for _ in 0..80 { ui.label("Scrollable body"); }
                                        });
                                    let body_bottom = ui.cursor().top() - ui.spacing().item_spacing.y;
                                    if footer.show(ui, draw) { *clicks += 1; }
                                    let (_, reserved, painted, _) = ui.ctx().data(|data| data.get_temp::<(egui::Rect, egui::Rect, egui::Rect, f32)>(egui::Id::unique("measured_footer_geometry"))).unwrap();
                                    assert!(body_bottom <= reserved.top() + 1.0 / scale);
                                    assert!(reserved.expand(1.0 / scale).contains_rect(painted));
                                });
                        },
                        0,
                    );
                let mut settled: Option<egui::Rect> = None;
                for pass in 0..40 {
                    clear_geometry(&harness.ctx);
                    harness.run_steps(1);
                    let rect = harness
                        .ctx
                        .data(|data| {
                            data.get_temp::<(egui::Rect, egui::Rect, egui::Rect, f32)>(
                                egui::Id::unique("measured_footer_geometry"),
                            )
                        })
                        .unwrap()
                        .0;
                    if pass == 8 {
                        settled = Some(rect);
                    }
                    if let Some(initial) = settled {
                        assert!(
                            (rect.height() - initial.height()).abs() <= 1.0 / scale,
                            "scale={scale}, width={width}, pass={pass}"
                        );
                    }
                }
                harness.get_by_label("Accept changes").click();
                harness.run_steps(2);
                assert_eq!(*harness.state(), 1);
            }
        }
    }
}

#[cfg(test)]
mod fixed_reserve_regression {
    use super::*;

    fn window_heights(measured: bool) -> Vec<f32> {
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(1000.0, 900.0))
            .build_ui_state(
                move |ui, heights: &mut Vec<f32>| {
                    let window = egui::Window::new("Footer reserve regression")
                        .default_size(egui::vec2(240.0, 300.0))
                        .show(ui.ctx(), |ui| {
                            let draw_footer = |ui: &mut egui::Ui| {
                                ui.add_space(4.0);
                                ui.separator();
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    let _ = ui.button("Apply changes");
                                    let _ = ui.button("Cancel changes");
                                    ui.label("The selected settings cannot be applied until all validation and preparation steps have finished. Please review the settings above.");
                                });
                            };
                            let footer = measured.then(|| MeasuredFooter::new(ui, draw_footer));
                            let body_height = match &footer {
                                Some(footer) => footer.body_height(ui),
                                // Exact former preferences reservation, deliberately retained
                                // only as the failing control for this regression.
                                None => (ui.available_height() - 36.0 - 12.0).max(200.0),
                            };
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .max_height(body_height)
                                .show(ui, |ui| {
                                    for _ in 0..80 {
                                        ui.label("Scrollable preferences body");
                                    }
                                });
                            if let Some(footer) = footer {
                                footer.show(ui, draw_footer);
                            } else {
                                draw_footer(ui);
                            }
                        });
                    if let Some(window) = window {
                        heights.push(window.response.rect.height());
                    }
                },
                Vec::new(),
            );
        harness.run_steps(24);
        harness.state().clone()
    }

    #[test]
    fn wrapped_footer_reproduces_fixed_reserve_growth_and_measured_layout_stays_stable() {
        let legacy = window_heights(false);
        let measured = window_heights(true);
        assert!(legacy.len() >= 8 && measured.len() >= 8);
        assert!(
            legacy.last().unwrap() - legacy[2] > 16.0,
            "the fixed 36+12 control must expose cumulative growth: {legacy:?}"
        );
        for height in &measured[8..] {
            assert!(
                (height - measured[8]).abs() <= 1.0,
                "measured footer must remove the growth: {measured:?}"
            );
        }
    }
}

#[cfg(test)]
#[path = "measured_footer_review_tests.rs"]
mod review_tests;
