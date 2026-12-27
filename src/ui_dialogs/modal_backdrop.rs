//! Native modal input boundary for resizable foreground windows.
/// Remember the opening frame locally to this viewport, including sizing passes.
/// Call with `active = false` when the confirmation closes or becomes modeless.
pub(super) fn confirmation_was_open(ctx: &egui::Context, id: egui::Id, active: bool) -> bool {
    let key = id.with(("confirmation_open_frame", ctx.viewport_id()));
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|data| {
        if !active {
            data.remove::<(u64, u64)>(key);
            return false;
        }
        let (opened, seen) = data.get_temp_mut_or_insert_with::<(u64, u64)>(key, || (frame, frame));
        if *seen != frame && seen.saturating_add(1) != frame {
            *opened = frame;
        }
        *seen = frame;
        *opened != frame
    })
}

pub(super) fn confirmation_escape(
    ctx: &egui::Context,
    layer: egui::LayerId,
    was_open: bool,
    escape: bool,
) -> bool {
    if was_open
        && escape
        && ctx.input(|input| input.key_pressed(egui::Key::Escape))
        && ctx.memory(|memory| memory.top_modal_layer() == Some(layer))
    {
        crate::app::App::consume_dialog_key(ctx, egui::Key::Escape);
        true
    } else {
        false
    }
}

pub(super) fn disable_without_fade(ui: &mut egui::Ui) {
    ui.visuals_mut().disabled_alpha = 1.0;
    ui.disable();
}

pub(super) struct ModalWindow {
    id: egui::Id,
}

impl ModalWindow {
    pub(super) fn is_top_modal(&self, ctx: &egui::Context, backdrop_id: egui::Id) -> bool {
        ctx.memory(|m| {
            m.top_modal_layer() == Some(egui::LayerId::new(self.layer().order, backdrop_id))
        })
    }

    pub(super) fn new(id: egui::Id) -> Self {
        Self { id }
    }

    pub(super) fn show_backdrop(&self, ctx: &egui::Context, backdrop_id: egui::Id) {
        let backdrop = egui::Modal::new(backdrop_id).frame(egui::Frame::NONE);
        let layer = backdrop.area.layer();
        // Areas drains sublayer registrations at end_pass: call only in modal phases.
        ctx.set_sublayer(layer, self.layer());
        // Match the shipped dialogs: keep modeless windows below this backdrop.
        // A later modal can remain underneath until this ModalWindow closes;
        // set_sublayer keeps its Window directly above its own backdrop.
        ctx.move_to_top(layer);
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
    fn section1202_modal_window_retains_existing_popup_order_across_passes() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let backdrop = egui::Id::unique("section1202_backdrop");
        let window = ModalWindow::new(egui::Id::unique("section1202_modal_window"));
        let popup = egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("section1202_popup"),
        );
        let other = egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("section1202_other_modal"),
        );
        let frame = |show_popup: bool| {
            ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 900.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::Modal::new(other.id).show(ctx, |ui| {
                        ui.label("other modal");
                    });
                    window.show_backdrop(ctx, backdrop);
                    window.window("modal window").show(ctx, |ui| {
                        ui.label("content");
                    });
                    if show_popup {
                        egui::Popup::new(
                            popup.id,
                            ctx.clone(),
                            egui::pos2(700.0, 100.0),
                            window.layer(),
                        )
                        .show(|ui| {
                            ui.label("independent popup");
                        });
                    }
                },
            )
            .drop_without_applying_deltas();
            ctx.memory(|m| {
                m.layer_ids()
                    .filter(|l| [other.id, backdrop, window.layer().id, popup.id].contains(&l.id))
                    .collect::<Vec<_>>()
            })
        };
        for _ in 0..3 {
            frame(false);
        }
        let backdrop_layer = egui::LayerId::new(egui::Order::Foreground, backdrop);
        assert_eq!(
            frame(true),
            vec![other, backdrop_layer, window.layer(), popup]
        );
        // Preserve the existing explicit backdrop raise over an independent popup.
        for _ in 0..3 {
            assert_eq!(
                frame(true),
                vec![other, popup, backdrop_layer, window.layer()]
            );
        }
    }

    #[test]
    fn confirmation_escape_requires_a_retained_modal_layer() {
        let ctx = egui::Context::default();
        let layer = egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("confirmation_escape_requires_modal_test"),
        );
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    assert!(ctx.memory(|memory| memory.top_modal_layer().is_none()));
                    assert!(!confirmation_escape(ctx, layer, true, true));
                    assert!(ctx.input(|input| input.key_pressed(egui::Key::Escape)));
                },
            )
            .drop_without_applying_deltas();
    }

    #[test]
    fn opaque_disabled_contents_preserves_widget_paint_and_local_style() {
        #[derive(Default)]
        struct State {
            disabled: bool,
            parent: Option<(bool, bool)>,
            peer: Option<(bool, bool, bool, f32)>,
            outer_alpha: Option<(f32, f32, f32)>,
        }

        fn assert_last_pass(state: &State) {
            let (before, root_alpha, context_alpha) = state.outer_alpha.unwrap();
            assert_eq!(state.parent, Some((!state.disabled, false)));
            assert_eq!(state.peer, Some((true, true, false, before)));
            assert_eq!(root_alpha, before);
            assert_eq!(context_alpha, before);
        }

        for theme in [
            crate::os_theme::ResolvedTheme::Light,
            crate::os_theme::ResolvedTheme::Dark,
        ] {
            let mut harness = crate::test_ui::builder()
                .with_context_setup(move |ctx| crate::os_theme::apply_resolved(ctx, theme))
                .build_ui_state(
                    |ui, state: &mut State| {
                        state.parent = None;
                        state.peer = None;
                        let before = ui.visuals().disabled_alpha;
                        egui::Window::new("parent paint").show(ui.ctx(), |ui| {
                            if state.disabled {
                                disable_without_fade(ui);
                            }
                            ui.label("parent text");
                            let button = ui.button("parent button");
                            // A new Area's sizing pass is invisible and disabled.
                            // Record every pass; assert only the final settled one.
                            state.parent = Some((button.enabled(), ui.is_sizing_pass()));
                            let mut checked = true;
                            ui.checkbox(&mut checked, "parent checkbox");
                        });
                        // A different Window in the same pass retains its own
                        // enabled state and the original disabled alpha.
                        egui::Window::new("unaffected peer")
                            .default_pos(egui::pos2(500.0, 40.0))
                            .show(ui.ctx(), |ui| {
                                ui.label("peer text");
                                let button = ui.button("peer button");
                                state.peer = Some((
                                    ui.is_enabled(),
                                    button.enabled(),
                                    ui.is_sizing_pass(),
                                    ui.visuals().disabled_alpha,
                                ));
                            });
                        state.outer_alpha = Some((
                            before,
                            ui.visuals().disabled_alpha,
                            ui.ctx().global_style().visuals.disabled_alpha,
                        ));
                    },
                    State::default(),
                );
            harness.run_steps(20);
            assert_last_pass(harness.state());
            let painted = harness.output().shapes.clone();
            harness.state_mut().disabled = true;
            harness.run_steps(12);
            assert_last_pass(harness.state());
            // Compare all frame, text and widget shapes, including colors/alpha.
            assert_eq!(harness.output().shapes, painted);
        }
    }

    #[test]
    fn active_modal_keeps_new_and_reopened_modeless_windows_below_backdrop() {
        for order in [egui::Order::Middle, egui::Order::Foreground] {
            for peer_first in [false, true] {
                let backdrop = egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::unique("active-backdrop"),
                );
                let peer = egui::LayerId::new(order, egui::Id::unique("modeless-peer"));
                let mut harness = crate::test_ui::builder()
                    .with_size(egui::vec2(1800.0, 1200.0))
                    .build_ui_state(
                        move |ui, state: &mut (bool, usize)| {
                            let ctx = ui.ctx();
                            let mut show_peer = |ctx: &egui::Context| {
                                if state.0 {
                                    egui::Window::new("modeless peer")
                                        .id(peer.id)
                                        .order(order)
                                        .default_pos(egui::pos2(1000.0, 40.0))
                                        .show(ctx, |ui| {
                                            if ui.button("peer action").clicked() {
                                                state.1 += 1;
                                            }
                                        });
                                }
                            };
                            if peer_first {
                                show_peer(ctx);
                            }
                            let modal = ModalWindow::new(egui::Id::unique("active-window"));
                            modal.show_backdrop(ctx, backdrop.id);
                            modal
                                .window("confirmation")
                                .default_pos(egui::pos2(40.0, 40.0))
                                .show(ctx, |ui| {
                                    ui.label("confirmation remains in front");
                                });
                            if !peer_first {
                                show_peer(ctx);
                            }
                        },
                        (false, 0),
                    );
                harness.run_steps(12);
                for _ in 0..2 {
                    harness.state_mut().0 = true;
                    harness.run_steps(12);
                    assert_eq!(harness.ctx.memory(|m| m.top_modal_layer()), Some(backdrop));
                    assert!(!harness.ctx.memory(|m| m.allows_interaction(peer)));
                    let layers: Vec<_> = harness.ctx.memory(|m| m.layer_ids().collect());
                    let at = |layer| layers.iter().position(|l| *l == layer).unwrap();
                    assert!(at(peer) < at(backdrop));
                    let pos = harness.get_by_label("peer action").rect().center();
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
                    assert_eq!(harness.state().1, 0);
                    harness.state_mut().0 = false;
                    harness.run_steps(12);
                }
            }
        }
    }

    #[test]
    fn top_modal_remains_operable_and_closing_it_reveals_remaining_modal() {
        struct State {
            open: [bool; 2],
            clicks: [usize; 2],
        }

        for window_kinds in [[true, false], [false, true], [true, true], [false, false]] {
            let backdrop_ids = [
                egui::Id::unique("first-backdrop"),
                egui::Id::unique("later-backdrop"),
            ];
            let window_ids = [
                egui::Id::unique("first-window"),
                egui::Id::unique("later-window"),
            ];
            let labels = ["close first", "close later"];
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(1800.0, 1200.0))
                .build_ui_state(
                    move |ui, state: &mut State| {
                        let ctx = ui.ctx();
                        for index in 0..2 {
                            if !state.open[index] {
                                continue;
                            }
                            let mut body = |ui: &mut egui::Ui| {
                                if ui.button(labels[index]).clicked() {
                                    state.clicks[index] += 1;
                                    state.open[index] = false;
                                }
                            };
                            if window_kinds[index] {
                                let modal = ModalWindow::new(window_ids[index]);
                                modal.show_backdrop(ctx, backdrop_ids[index]);
                                modal
                                    .window(if index == 0 { "first" } else { "later" })
                                    .default_pos(egui::pos2(
                                        if index == 0 { 40.0 } else { 1000.0 },
                                        40.0,
                                    ))
                                    .show(ctx, &mut body);
                            } else {
                                egui::Modal::new(backdrop_ids[index]).show(ctx, &mut body);
                            }
                        }
                    },
                    State {
                        open: [true, false],
                        clicks: [0, 0],
                    },
                );
            harness.run_steps(12);
            harness.state_mut().open[1] = true;
            harness.run_steps(20);

            // In the current Areas implementation, the first ModalWindow
            // overtakes a later ordinary Modal. Two ModalWindows both request
            // the top, so their retained relative order decides the winner.
            // The invariant is that the actual top modal stays operable.
            for _ in 0..2 {
                let top = harness.ctx.memory(|m| m.top_modal_layer()).unwrap();
                let index = backdrop_ids.iter().position(|id| *id == top.id).unwrap();
                assert!(harness.state().open[index]);
                let content_layer = if window_kinds[index] {
                    egui::LayerId::new(egui::Order::Foreground, window_ids[index])
                } else {
                    top
                };
                assert!(harness.ctx.memory(|m| m.allows_interaction(content_layer)));
                if window_kinds[index] {
                    let layers: Vec<_> = harness.ctx.memory(|m| m.layer_ids().collect());
                    let at = layers.iter().position(|layer| *layer == top).unwrap();
                    assert_eq!(layers[at + 1], content_layer);
                }
                let pos = harness.get_by_label(labels[index]).rect().center();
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
                assert_eq!(harness.state().clicks[index], 1);
                assert!(!harness.state().open[index]);
                harness.run_steps(12);
                let remaining = harness.state().open.iter().position(|open| *open);
                assert_eq!(
                    harness.ctx.memory(|m| m.top_modal_layer()),
                    remaining.map(|index| egui::LayerId::new(
                        egui::Order::Foreground,
                        backdrop_ids[index]
                    ))
                );
            }
            assert_eq!(harness.state().clicks, [1, 1]);
            assert_eq!(harness.state().open, [false, false]);
        }
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use egui_kittest::kittest::{NodeT, Queryable};

    pub(crate) fn check_held_history_clear_release_after_child_request(
        existing_child: Option<egui::Id>,
        prepare: impl Fn(&mut crate::app::App),
        request: impl Fn(&mut crate::app::App),
        draw_child: impl Fn(&mut crate::app::App, &egui::Context),
        close_child: impl Fn(&mut crate::app::App),
    ) {
        use crate::reading_history_db::{ReadingHistoryEntry, ReadingHistoryKind};
        use crate::ui_dialogs::preferences::{PreferencesOpenRequest, PreferencesPage};
        for theme in [
            crate::os_theme::ResolvedTheme::Light,
            crate::os_theme::ResolvedTheme::Dark,
        ] {
            let mut app = crate::app::setup_app_for_test();
            app.reading_history_db
                .as_ref()
                .unwrap()
                .upsert(
                    ReadingHistoryEntry::new(
                        "C:/test-history/book.zip".into(),
                        ReadingHistoryKind::Zip,
                        None,
                        "book.zip".into(),
                        Some(1),
                        Some(2),
                    ),
                    1000,
                )
                .unwrap();
            app.open_preferences_request(PreferencesOpenRequest {
                page: PreferencesPage::PlaybackResume,
                anchor: Some("resume/history-enabled"),
            });
            prepare(&mut app);
            let mut harness = crate::test_ui::builder()
                .with_context_setup(move |ctx| {
                    crate::ui_fonts::configure_fonts(ctx);
                    crate::os_theme::apply_resolved(ctx, theme);
                })
                .with_size(egui::vec2(2400.0, 1600.0))
                .build_ui_state(
                    |ui, app| {
                        app.update_ime_state(ui.ctx());
                        app.show_preferences_dialog(ui.ctx());
                        draw_child(app, ui.ctx());
                    },
                    app,
                );
            harness.run_steps(20);
            if let Some(id) = existing_child {
                let layer = egui::LayerId::new(egui::Order::Foreground, id);
                let mut area = egui::AreaState::load(&harness.ctx, id).unwrap();
                area.set_left_top_pos(egui::pos2(1300.0, 40.0));
                harness
                    .ctx
                    .memory_mut(|m| m.areas_mut().set_state(layer, area));
                harness.run_steps(12);
            }
            let pos = harness
                .get_by_label("閲覧履歴をすべてクリア")
                .rect()
                .center();
            if let Some(id) = existing_child {
                assert!(
                    !harness
                        .ctx
                        .memory(|m| m.area_rect(id))
                        .unwrap()
                        .contains(pos)
                );
            }
            harness.event(egui::Event::PointerMoved(pos));
            harness.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            });
            harness.run_steps(1);
            assert!(harness.ctx.memory(|m| m.top_modal_layer()).is_none());
            request(harness.state_mut());
            harness.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            });
            harness.run_steps(1);
            let state = harness.state().pref_state.as_ref().unwrap();
            assert!(!state.reading_history_clear_requested);
            assert!(state.reading_history_clear_result.is_none());
            assert_eq!(
                harness.state().reading_history_db.as_ref().unwrap().count(),
                1
            );
            close_child(harness.state_mut());
            harness.run_steps(12);
            let pos = harness
                .get_by_label("閲覧履歴をすべてクリア")
                .rect()
                .center();
            click_at(&mut harness, pos);
            assert_eq!(
                harness.state().reading_history_db.as_ref().unwrap().count(),
                0
            );
        }
    }

    pub(crate) fn check_held_parent_ok_release_after_child_request(
        request: impl Fn(&mut crate::app::App),
        draw_child: impl Fn(&mut crate::app::App, &egui::Context),
        child_open: impl Fn(&crate::app::App) -> bool,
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
            let mut harness = crate::test_ui::builder()
                .with_context_setup(move |ctx| {
                    crate::ui_fonts::configure_fonts(ctx);
                    crate::os_theme::apply_resolved(ctx, theme);
                })
                .with_size(egui::vec2(2400.0, 1600.0))
                .build_ui_state(
                    |ui, app| {
                        app.update_ime_state(ui.ctx());
                        draw_child(app, ui.ctx());
                        app.show_preferences_dialog(ui.ctx());
                    },
                    app,
                );
            harness.run_steps(20);
            let live =
                serde_json::to_value(harness.state().settings.preferences_snapshot()).unwrap();
            harness
                .state_mut()
                .pref_state
                .as_mut()
                .unwrap()
                .settings
                .thumb_show_type_icon ^= true;
            harness.run_steps(4);
            let draft = serde_json::to_value(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .preferences_snapshot(),
            )
            .unwrap();
            let pos = harness.get_by_label("  OK  ").rect().center();
            harness.event(egui::Event::PointerMoved(pos));
            harness.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            });
            harness.run_steps(1);
            // Simulate a keyboard activation creating a child after its draw
            // slot. Release the already-held OK in its first visible pass.
            assert!(harness.ctx.memory(|m| m.top_modal_layer()).is_none());
            request(harness.state_mut());
            assert!(child_open(harness.state()));
            harness.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            });
            harness.run_steps(1);
            assert!(harness.state().show_preferences);
            assert!(!harness.state().show_preferences_discard_confirm);
            assert!(child_open(harness.state()));
            assert_eq!(
                serde_json::to_value(harness.state().settings.preferences_snapshot()).unwrap(),
                live
            );
            assert_eq!(
                serde_json::to_value(
                    harness
                        .state()
                        .pref_state
                        .as_ref()
                        .unwrap()
                        .settings
                        .preferences_snapshot()
                )
                .unwrap(),
                draft
            );
        }
    }

    pub(crate) fn check_model_confirmation_without_preferences(
        init: impl Fn(&mut crate::app::App),
        draw: impl Fn(&mut crate::app::App, &egui::Context),
        confirmation_label: &str,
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
            assert!(
                harness
                    .get_by_label(confirmation_label)
                    .rect()
                    .is_positive()
            );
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

    // Production draw order is supplied by the caller. Workers use test channels
    // kept alive by the owning test; no model or native inference is started.
    pub(crate) fn check_real_progress_peer(
        app: crate::app::AppTestEnvForTest,
        draw: impl Fn(&mut crate::app::App, &egui::Context),
        stopping: impl Fn(&crate::app::App) -> bool,
        child: egui::Id,
    ) {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(2400.0, 1600.0))
            .build_ui_state(|ui, app| draw(app, ui.ctx()), app);
        harness.run_steps(20);
        let move_window = |id, order, pos| {
            let mut area = egui::AreaState::load(&harness.ctx, id).unwrap();
            area.set_left_top_pos(pos);
            harness.ctx.memory_mut(|m| {
                m.areas_mut().set_state(egui::LayerId::new(order, id), area);
            });
        };
        move_window(child, egui::Order::Foreground, egui::pos2(1300.0, 40.0));
        for id in ["caption_job_progress", "auto_tag_job_progress"] {
            let id = egui::Id::unique(id);
            if egui::AreaState::load(&harness.ctx, id).is_some() {
                move_window(id, egui::Order::Middle, egui::pos2(1300.0, 650.0));
            }
        }
        harness.run_steps(12);
        assert!(harness.ctx.memory(|m| m.top_modal_layer()).is_none());
        assert_opaque(&harness, window_layer("環境設定"));
        for label in ["  OK  ", "キャンセル"] {
            let parent = harness
                .ctx
                .memory(|m| m.area_rect(window_layer("環境設定").id))
                .unwrap();
            let pos = harness
                .get_all_by_label(label)
                .find(|n| parent.contains_rect(n.rect()))
                .unwrap()
                .rect()
                .center();
            click_at(&mut harness, pos);
            assert!(harness.state().show_preferences);
        }
        let parent = harness
            .ctx
            .memory(|m| m.area_rect(window_layer("環境設定").id))
            .unwrap();
        let pos = harness
            .get_all_by_label("Close window")
            .find(|n| parent.contains_rect(n.rect()))
            .unwrap()
            .rect()
            .center();
        click_at(&mut harness, pos);
        assert!(harness.state().show_preferences);
        let pos = harness.get_by_label("中止").rect().center();
        assert!(
            !harness
                .ctx
                .memory(|m| m.area_rect(child))
                .unwrap()
                .contains(pos)
        );
        click_at(&mut harness, pos);
        assert!(stopping(harness.state()));
        // Cancelling the confirmation remains possible after stopping the peer.
        let child_rect = harness.ctx.memory(|m| m.area_rect(child)).unwrap();
        let pos = harness
            .get_all_by_label("今はしない")
            .chain(harness.get_all_by_label("キャンセル"))
            .find(|n| child_rect.contains_rect(n.rect()))
            .unwrap()
            .rect()
            .center();
        click_at(&mut harness, pos);
        harness.run_steps(4);
        assert!(!harness.state().tagger_setup.modal_open());
        assert!(!harness.state().vlm_setup.modal_open());
        assert!(harness.state().show_preferences);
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
        check_child_impl(
            init,
            draw,
            is_open,
            modal,
            child,
            close_label,
            restore,
            false,
        );
    }

    pub(crate) fn check_modeless_child(
        init: impl Fn(&mut crate::app::App),
        draw: impl Fn(&mut crate::app::App, &egui::Context) + 'static,
        is_open: impl Fn(&crate::app::App) -> bool,
        modal: egui::LayerId,
        child: egui::LayerId,
        close_label: &str,
        restore: bool,
    ) {
        check_child_impl(
            init,
            draw,
            is_open,
            modal,
            child,
            close_label,
            restore,
            true,
        );
    }

    fn check_child_impl(
        init: impl Fn(&mut crate::app::App),
        draw: impl Fn(&mut crate::app::App, &egui::Context) + 'static,
        is_open: impl Fn(&crate::app::App) -> bool,
        modal: egui::LayerId,
        child: egui::LayerId,
        close_label: &str,
        restore: bool,
        modeless: bool,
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
                        if modeless && child.id == egui::Id::unique("tagger_model_dialog") {
                            draw(app, ui.ctx());
                            app.show_preferences_dialog(ui.ctx());
                        } else {
                            app.show_preferences_dialog(ui.ctx());
                            draw(app, ui.ctx());
                        }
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
            assert_eq!(
                harness.ctx.memory(|m| m.top_modal_layer()),
                (!modeless).then_some(modal)
            );
            let parent = window_layer("環境設定");
            assert_eq!(
                harness.ctx.memory(|m| m.allows_interaction(parent)),
                modeless
            );
            assert_opaque(&harness, parent);
            if restore {
                let layer = window_layer("設定の復元");
                assert_opaque(&harness, layer);
                assert!(!harness.ctx.memory(|m| m.allows_interaction(layer)));
            }
            for layer in [Some(parent), restore.then_some(window_layer("設定の復元"))]
                .into_iter()
                .flatten()
            {
                let rect = harness.ctx.memory(|m| m.area_rect(layer.id)).unwrap();
                let close = harness
                    .get_all_by_label("Close window")
                    .find(|node| rect.contains_rect(node.rect()))
                    .unwrap();
                assert!(close.accesskit_node().is_disabled());
            }
            let color = egui::Modal::new(modal.id).backdrop_color;
            assert_eq!(
                painted_rects(harness.output())
                    .iter()
                    .any(|r| r.rect == harness.ctx.content_rect() && r.fill == color),
                !modeless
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
        harness
            .input_mut()
            .events
            .push(egui::Event::PointerMoved(pos));
        harness.run_steps(1);
        for pressed in [true, false] {
            if !pressed {
                assert!(harness.ctx.input(|i| i.pointer.could_any_button_be_click()));
            }
            harness.input_mut().events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            harness.run_steps(1);
            if !pressed {
                // A click that opens a small window discards its pass, and the
                // repeated pass no longer carries the event.
                assert!(
                    harness.ctx.input(|i| i.pointer.primary_clicked())
                        || harness.output().platform_output.num_completed_passes > 1
                );
            }
        }
    }
}
