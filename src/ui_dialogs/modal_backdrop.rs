//! Native modal input boundary for resizable foreground windows.
pub(super) fn preferences_model_backdrop(preferences_open: bool, modal_open: bool) -> bool {
    preferences_open && modal_open
}

pub(super) struct ModalWindow {
    id: egui::Id,
}

impl ModalWindow {
    pub(super) fn new(id: egui::Id) -> Self {
        Self { id }
    }

    pub(super) fn show_backdrop(&self, ctx: &egui::Context, backdrop_id: egui::Id) {
        let backdrop = egui::Modal::new(backdrop_id).frame(egui::Frame::NONE);
        let layer = backdrop.area.layer();
        // Areas drains sublayer registrations at end_pass: call only in modal phases.
        ctx.set_sublayer(layer, self.layer());
        // Area::begin raises a newly visible backdrop. Raising it every pass
        // would overtake later modals/popups. set_sublayer preserves adjacency
        // even when the child Window already existed before this backdrop.
        backdrop.show(ctx, |_| {});
    }

    pub(super) fn layer(&self) -> egui::LayerId {
        egui::LayerId::new(egui::Order::Foreground, self.id)
    }

    pub(super) fn window<'a>(&self, title: impl egui::IntoAtoms<'a>) -> egui::Window<'a> {
        egui::Window::new(title)
            .id(self.id)
            .order(self.layer().order)
    }
}

#[cfg(test)]
mod stacking_tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn later_modal_keeps_top_layer_and_pointer_input_in_both_orders() {
        for (first_window, later_window) in [(true, false), (false, true), (true, true)] {
            let later_id = egui::Id::unique("later-backdrop");
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(1800.0, 1200.0))
                .build_ui_state(
                    move |ui, state: &mut (bool, usize)| {
                        let ctx = ui.ctx();
                        for (later, window, active) in
                            [(false, first_window, true), (true, later_window, state.0)]
                        {
                            let backdrop_id = if later {
                                later_id
                            } else {
                                egui::Id::unique("first-backdrop")
                            };
                            let mut body = |ui: &mut egui::Ui| {
                                if ui
                                    .button(if later {
                                        "later action"
                                    } else {
                                        "first action"
                                    })
                                    .clicked()
                                    && later
                                {
                                    state.1 += 1;
                                }
                            };
                            if window {
                                let modal = ModalWindow::new(egui::Id::unique(if later {
                                    "later-window"
                                } else {
                                    "first-window"
                                }));
                                if active {
                                    modal.show_backdrop(ctx, backdrop_id);
                                }
                                // The later Window already exists before its backdrop.
                                modal
                                    .window(if later { "later" } else { "first" })
                                    .default_pos(egui::pos2(
                                        if later { 1000.0 } else { 40.0 },
                                        40.0,
                                    ))
                                    .show(ctx, &mut body);
                            } else if active {
                                egui::Modal::new(backdrop_id).show(ctx, &mut body);
                            }
                        }
                    },
                    (false, 0),
                );
            harness.run_steps(12);
            harness.state_mut().0 = true;
            harness.run_steps(20);
            let later_layer = egui::LayerId::new(egui::Order::Foreground, later_id);
            assert_eq!(
                harness.ctx.memory(|m| m.top_modal_layer()),
                Some(later_layer)
            );
            if later_window {
                let layers: Vec<_> = harness.ctx.memory(|m| m.layer_ids().collect());
                let at = layers.iter().position(|l| *l == later_layer).unwrap();
                assert_eq!(layers[at + 1].id, egui::Id::unique("later-window"));
            }
            let pos = harness.get_by_label("later action").rect().center();
            harness.event(egui::Event::PointerMoved(pos));
            for pressed in [true, false] {
                harness.event(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
                harness.run_steps(1);
            }
            assert_eq!(harness.state().1, 1);
            harness.run_steps(12);
            assert_eq!(
                harness.ctx.memory(|m| m.top_modal_layer()),
                Some(later_layer)
            );
        }
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use egui_kittest::kittest::Queryable;

    pub(crate) fn check_model_confirmation_without_preferences(
        init: impl Fn(&mut crate::app::App),
        draw: impl Fn(&mut crate::app::App, &egui::Context),
    ) {
        for theme in [
            crate::os_theme::ResolvedTheme::Light,
            crate::os_theme::ResolvedTheme::Dark,
        ] {
            let mut app = crate::app::setup_app_for_test();
            assert!(!app.show_preferences);
            init(&mut app);
            let mut harness = crate::test_ui::builder()
                .with_context_setup(move |ctx| {
                    crate::ui_fonts::configure_fonts(ctx);
                    crate::os_theme::apply_resolved(ctx, theme);
                })
                .with_size(egui::vec2(1800.0, 1200.0))
                .build_ui_state(
                    |ui, state: &mut (crate::app::AppTestEnvForTest, usize)| {
                        egui::Window::new("progress peer")
                            .default_pos(egui::pos2(1100.0, 40.0))
                            .show(ui.ctx(), |ui| {
                                if ui.button("stop peer").clicked() {
                                    state.1 += 1;
                                }
                            });
                        draw(&mut state.0, ui.ctx());
                    },
                    (app, 0),
                );
            harness.run_steps(20);
            let peer = window_layer("progress peer");
            assert!(harness.ctx.memory(|m| m.top_modal_layer()).is_none());
            assert!(harness.ctx.memory(|m| m.allows_interaction(peer)));
            let color = egui::Modal::new(egui::Id::unique("unused")).backdrop_color;
            assert!(
                !painted_rects(harness.output())
                    .iter()
                    .any(|r| r.rect == harness.ctx.content_rect() && r.fill == color)
            );
            let pos = harness.get_by_label("stop peer").rect().center();
            harness.event(egui::Event::PointerMoved(pos));
            for pressed in [true, false] {
                harness.event(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
                harness.run_steps(1);
            }
            assert_eq!(harness.state().1, 1);
        }
    }

    pub(crate) fn window_layer(title: &str) -> egui::LayerId {
        egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::unique(Some(std::borrow::Cow::Borrowed(title))),
        )
    }

    pub(crate) fn assert_opaque(
        harness: &egui_kittest::Harness<'_, crate::app::AppTestEnvForTest>,
        layer: egui::LayerId,
    ) {
        let fill = egui::Frame::window(&harness.ctx.global_style()).fill;
        assert_eq!(fill.a(), 255);
        let window = harness.ctx.memory(|m| m.area_rect(layer.id)).unwrap();
        assert!(
            painted_rects(harness.output())
                .iter()
                .any(|r| (r.rect.left() - window.left()).abs() <= 1.0
                    && (r.rect.width() - window.width()).abs() <= 1.0
                    && (r.rect.height() - window.height()).abs() <= 1.0
                    && r.fill == fill),
            "opaque frame: {layer:?}"
        );
    }

    // Exercise the real preferences handler and the real child renderer, with
    // disposable App state. No addon polling, file picker, or product app.
    pub(crate) fn check_child(
        init: impl Fn(&mut crate::app::App),
        draw: impl Fn(&mut crate::app::App, &egui::Context) + 'static,
        is_open: impl Fn(&crate::app::App) -> bool,
        modal: egui::LayerId,
        child: egui::LayerId,
        close_label: &str,
        restore: bool,
    ) {
        use crate::ui_dialogs::preferences::{PreferencesOpenRequest, PreferencesPage};
        for theme in [
            crate::os_theme::ResolvedTheme::Light,
            crate::os_theme::ResolvedTheme::Dark,
        ] {
            let mut app = crate::app::setup_app_for_test();
            app.open_preferences_request(PreferencesOpenRequest {
                page: PreferencesPage::Startup,
                anchor: None,
            });
            init(&mut app);
            let mut harness = crate::test_ui::builder()
                .with_context_setup(move |ctx| {
                    crate::ui_fonts::configure_fonts(ctx);
                    crate::ime_focus::install_ime_input_policy(ctx);
                    crate::os_theme::apply_resolved(ctx, theme);
                })
                .with_size(egui::vec2(2400.0, 1600.0))
                .build_ui_state(
                    |ui, app| {
                        app.update_ime_state(ui.ctx());
                        app.show_preferences_dialog(ui.ctx());
                        draw(app, ui.ctx());
                    },
                    app,
                );
            harness.run_steps(20);
            if restore {
                let layer = window_layer("設定の復元");
                let mut area = egui::AreaState::load(&harness.ctx, layer.id).unwrap();
                area.set_left_top_pos(egui::pos2(1450.0, 40.0));
                harness
                    .ctx
                    .memory_mut(|m| m.areas_mut().set_state(layer, area));
                harness.run_steps(12);
            }
            if child != modal {
                let mut area = egui::AreaState::load(&harness.ctx, child.id).unwrap();
                area.set_left_top_pos(egui::pos2(1300.0, 40.0));
                harness
                    .ctx
                    .memory_mut(|m| m.areas_mut().set_state(child, area));
                harness.run_steps(12);
            }
            assert_eq!(harness.ctx.memory(|m| m.top_modal_layer()), Some(modal));
            let parent = window_layer("環境設定");
            assert!(!harness.ctx.memory(|m| m.allows_interaction(parent)));
            assert_opaque(&harness, parent);
            if restore {
                let layer = window_layer("設定の復元");
                assert_opaque(&harness, layer);
                assert!(!harness.ctx.memory(|m| m.allows_interaction(layer)));
            }
            let color = egui::Modal::new(modal.id).backdrop_color;
            assert!(
                painted_rects(harness.output())
                    .iter()
                    .any(|r| r.rect == harness.ctx.content_rect() && r.fill == color)
            );
            let selected = harness.state().pref_state.as_ref().unwrap().selected;
            let parent_rect = harness.ctx.memory(|m| m.area_rect(parent.id)).unwrap();
            let pos = harness
                .get_all_by_label("キャンセル")
                .find(|n| parent_rect.contains_rect(n.rect()))
                .unwrap()
                .rect()
                .center();
            assert!(
                !harness
                    .ctx
                    .memory(|m| m.area_rect(child.id))
                    .unwrap()
                    .contains(pos)
            );
            click_at(&mut harness, pos);
            assert!(harness.state().show_preferences);
            assert_eq!(
                harness.state().pref_state.as_ref().unwrap().selected,
                selected
            );
            assert!(is_open(harness.state()));
            for label in ["  OK  ", "全体設定"] {
                let target = harness.get_by_label(label).rect().center();
                assert!(
                    !harness
                        .ctx
                        .memory(|m| m.area_rect(child.id))
                        .unwrap()
                        .contains(target)
                );
                click_at(&mut harness, target);
                assert!(harness.state().show_preferences);
                assert_eq!(
                    harness.state().pref_state.as_ref().unwrap().selected,
                    selected
                );
                assert!(is_open(harness.state()));
            }
            // Restore's title close control is also behind transfer, and must
            // stay blocked even though its Window remains enabled.
            if restore {
                let rect = harness
                    .ctx
                    .memory(|m| m.area_rect(window_layer("設定の復元").id))
                    .unwrap();
                let pos = harness
                    .get_all_by_label("Close window")
                    .find(|n| rect.contains_rect(n.rect()))
                    .unwrap()
                    .rect()
                    .center();
                assert!(
                    !harness
                        .ctx
                        .memory(|m| m.area_rect(child.id))
                        .unwrap()
                        .contains(pos)
                );
                click_at(&mut harness, pos);
                assert!(harness.state().show_settings_restore);
                assert!(is_open(harness.state()));
            }
            let rect = harness.ctx.memory(|m| m.area_rect(child.id)).unwrap();
            let close = harness
                .get_all_by_label(close_label)
                .find(|n| rect.contains_rect(n.rect()))
                .unwrap()
                .rect()
                .center();
            click_at(&mut harness, close);
            harness.run_steps(12);
            assert!(!is_open(harness.state()));
            assert!(harness.state().show_preferences);
            assert!(harness.ctx.memory(|m| m.allows_interaction(parent)));
            if restore {
                let rect = harness
                    .ctx
                    .memory(|m| m.area_rect(window_layer("設定の復元").id))
                    .unwrap();
                let close = harness
                    .get_all_by_label("Close window")
                    .find(|n| rect.contains_rect(n.rect()))
                    .unwrap()
                    .rect()
                    .center();
                click_at(&mut harness, close);
                harness.run_steps(4);
                assert!(!harness.state().show_settings_restore);
            }
            let tree = harness.get_by_label("全体設定").rect().center();
            click_at(&mut harness, tree);
            assert_eq!(
                harness.state().pref_state.as_ref().unwrap().selected,
                PreferencesPage::General
            );
            // Positive control: identical parent control after child cancellation.
            click_at(&mut harness, pos);
            harness.run_steps(4);
            assert!(!harness.state().show_preferences);
        }
    }
    pub(crate) fn painted_rects(output: &egui::FullOutput) -> Vec<&egui::epaint::RectShape> {
        fn collect<'a>(shape: &'a egui::Shape, rects: &mut Vec<&'a egui::epaint::RectShape>) {
            match shape {
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        collect(shape, rects);
                    }
                }
                egui::Shape::Rect(rect) => rects.push(rect),
                _ => {}
            }
        }
        let mut rects = Vec::new();
        for shape in &output.shapes {
            collect(&shape.shape, &mut rects);
        }
        rects
    }

    pub(crate) fn click_at(
        harness: &mut egui_kittest::Harness<'_, crate::app::AppTestEnvForTest>,
        pos: egui::Pos2,
    ) {
        harness.event(egui::Event::PointerMoved(pos));
        for pressed in [true, false] {
            harness.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            harness.run_steps(1);
        }
    }
}
