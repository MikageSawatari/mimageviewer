//! Pointer regression coverage for the transparent ZIP modal barrier (1.1224).
use super::*;
use egui_kittest::{Harness, kittest::Queryable};

const SIZE: egui::Vec2 = egui::vec2(1093.0, 614.0);
const OUTSIDE: [egui::Pos2; 2] = [egui::pos2(750.0, 500.0), egui::pos2(750.0, 5.0)];

#[derive(Clone, Copy)]
enum TestPhase {
    Confirm,
    Copying,
    Result,
}

struct State {
    phase: Option<TestPhase>,
    barrier_only: bool,
    last_action: Option<Action>,
    canvas_actions: usize,
    panel_actions: usize,
    panel_rect: egui::Rect,
    later_window_open: bool,
    later_window_actions: usize,
    later_button_rect: egui::Rect,
}

impl Default for State {
    fn default() -> Self {
        Self {
            phase: None,
            barrier_only: false,
            last_action: None,
            canvas_actions: 0,
            panel_actions: 0,
            panel_rect: egui::Rect::NOTHING,
            later_window_open: false,
            later_window_actions: 0,
            later_button_rect: egui::Rect::NOTHING,
        }
    }
}

fn harness() -> Harness<'static, State> {
    crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(SIZE)
        .build_ui_state(
            |ui, state: &mut State| {
                let ctx = ui.ctx();
                egui::Area::new(egui::Id::unique("zip_1224_canvas"))
                    .order(egui::Order::Middle)
                    .fixed_pos(egui::Pos2::ZERO)
                    .movable(false)
                    .show(ctx, |ui| {
                        if ui.allocate_response(SIZE, egui::Sense::click()).clicked() {
                            state.canvas_actions += 1;
                        }
                    });
                egui::Area::new(egui::Id::unique("zip_1224_panel"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(egui::pos2(850.0, 80.0))
                    .movable(false)
                    .show(ctx, |ui| {
                        let response =
                            ui.add_sized(egui::vec2(180.0, 100.0), egui::Button::new("背面パネル"));
                        state.panel_rect = response.rect;
                        if response.clicked() {
                            state.panel_actions += 1;
                        }
                    });
                if let Some(phase) = state.phase {
                    let summary = Summary {
                        images: 2,
                        bytes: 100,
                        rows: 0,
                        auxiliary: 0,
                    };
                    let phase = match phase {
                        TestPhase::Confirm => Phase::Confirm(&summary),
                        TestPhase::Copying => Phase::Copying {
                            images: 1,
                            total: 2,
                            bytes: 50,
                        },
                        TestPhase::Result => Phase::Result {
                            message: "ZIP を作成しました。",
                            success: true,
                        },
                    };
                    if let Some(action) = draw(
                        ctx,
                        Path::new("C:/photos"),
                        Path::new("C:/photos.zip"),
                        phase,
                        true,
                        false,
                    ) {
                        state.last_action = Some(action);
                        state.phase = None;
                    }
                } else if state.barrier_only {
                    block_background(ctx);
                }
                if state.later_window_open {
                    egui::Window::new("後から開いた窓")
                        .id(egui::Id::unique("zip_1224_later_window"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(egui::pos2(820.0, 280.0))
                        .fixed_size(egui::vec2(180.0, 100.0))
                        .collapsible(false)
                        .resizable(false)
                        .show(ctx, |ui| {
                            let response = ui.button("後から開いた窓のボタン");
                            state.later_button_rect = response.rect;
                            if response.clicked() {
                                state.later_window_actions += 1;
                            }
                        });
                }
            },
            State::default(),
        )
}

fn click(h: &mut Harness<'_, State>, pos: egui::Pos2, batched: bool) {
    if batched {
        h.input_mut().events.push(egui::Event::PointerMoved(pos));
        for pressed in [true, false] {
            h.input_mut().events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        h.step();
    } else {
        h.hover_at(pos);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            h.step();
        }
    }
    h.run();
}

fn assert_modal_ownership(h: &Harness<'_, State>) {
    let barrier = egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("image_folder_zip_input_barrier"),
    );
    let window = egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("image_folder_zip_modal"),
    );
    let panel = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("zip_1224_panel"));
    h.ctx.memory(|memory| {
        let layers: Vec<_> = memory.layer_ids().collect();
        let at = |layer| {
            layers
                .iter()
                .position(|&candidate| candidate == layer)
                .unwrap()
        };
        assert!(at(panel) < at(barrier));
        assert_eq!(at(barrier) + 1, at(window));
        assert_eq!(memory.top_modal_layer(), Some(barrier));
        assert!(memory.allows_interaction(window));
        assert!(!memory.allows_interaction(panel));
    });
}

#[test]
fn image_folder_zip_1224_outside_click_preserves_buttons_and_title_close() {
    for batched in [false, true] {
        for outside in OUTSIDE {
            for phase in [TestPhase::Confirm, TestPhase::Copying, TestPhase::Result] {
                for title_close in [false, true] {
                    let mut h = harness();
                    h.state_mut().phase = Some(phase);
                    h.run();
                    click(&mut h, outside, batched);
                    let result = matches!(phase, TestPhase::Result);
                    let label = if title_close {
                        "Close window"
                    } else if result {
                        "閉じる"
                    } else {
                        "取消"
                    };
                    h.get_by_role_and_label(egui::accesskit::Role::Button, label)
                        .click();
                    h.run();
                    assert_eq!(
                        h.state().last_action,
                        Some(if result {
                            Action::Close
                        } else {
                            Action::Cancel
                        })
                    );
                    assert!(h.state().phase.is_none());
                }
            }
            let mut h = harness();
            h.state_mut().phase = Some(TestPhase::Confirm);
            h.run();
            click(&mut h, outside, batched);
            h.get_by_label("ZIP に変換").click();
            h.run();
            assert_eq!(h.state().last_action, Some(Action::Convert));
        }
    }
}

#[test]
fn image_folder_zip_1224_outside_click_preserves_modal_ownership() {
    for batched in [false, true] {
        for phase in [TestPhase::Confirm, TestPhase::Copying, TestPhase::Result] {
            let mut h = harness();
            h.state_mut().phase = Some(phase);
            h.run();
            for outside in OUTSIDE {
                click(&mut h, outside, batched);
                assert_modal_ownership(&h);
            }
        }
    }
}

#[test]
fn image_folder_zip_1224_background_blocked_until_window_closes() {
    for batched in [false, true] {
        let mut h = harness();
        h.run();
        let panel = h.state().panel_rect.center();
        for outside in OUTSIDE {
            click(&mut h, outside, batched);
        }
        click(&mut h, panel, batched);
        assert_eq!((h.state().canvas_actions, h.state().panel_actions), (2, 1));
        h.state_mut().phase = Some(TestPhase::Result);
        h.run();
        for outside in OUTSIDE {
            click(&mut h, outside, batched);
        }
        click(&mut h, panel, batched);
        assert_eq!((h.state().canvas_actions, h.state().panel_actions), (2, 1));
        h.get_by_label("閉じる").click();
        h.run();
        assert!(h.state().phase.is_none());
        for outside in OUTSIDE {
            click(&mut h, outside, batched);
        }
        click(&mut h, panel, batched);
        assert_eq!((h.state().canvas_actions, h.state().panel_actions), (4, 2));
    }
}

#[test]
fn image_folder_zip_1224_barrier_only_blocks_until_removed() {
    for batched in [false, true] {
        let mut h = harness();
        h.run();
        let panel = h.state().panel_rect.center();
        click(&mut h, OUTSIDE[0], batched);
        click(&mut h, panel, batched);
        assert_eq!((h.state().canvas_actions, h.state().panel_actions), (1, 1));
        h.state_mut().barrier_only = true;
        h.run();
        for outside in OUTSIDE {
            click(&mut h, outside, batched);
        }
        click(&mut h, panel, batched);
        assert_eq!((h.state().canvas_actions, h.state().panel_actions), (1, 1));
        h.state_mut().barrier_only = false;
        h.run();
        for outside in OUTSIDE {
            click(&mut h, outside, batched);
        }
        click(&mut h, panel, batched);
        assert_eq!((h.state().canvas_actions, h.state().panel_actions), (3, 2));
    }
}

fn assert_later_window_order(h: &Harness<'_, State>, above_barrier: bool) {
    let barrier = egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("image_folder_zip_input_barrier"),
    );
    let later = egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("zip_1224_later_window"),
    );
    h.ctx.memory(|memory| {
        let layers: Vec<_> = memory.layer_ids().collect();
        let at = |layer| {
            layers
                .iter()
                .position(|&candidate| candidate == layer)
                .unwrap()
        };
        assert_eq!(at(later) > at(barrier), above_barrier);
        assert_eq!(memory.allows_interaction(later), above_barrier);
    });
}

#[test]
fn image_folder_zip_1224_later_window_stays_interactive_until_closed() {
    for batched in [false, true] {
        let mut h = harness();
        h.state_mut().phase = Some(TestPhase::Copying);
        h.run();
        // Create a separate Foreground window only after ZIP is already visible.
        h.state_mut().later_window_open = true;
        h.run();
        for expected in 1..=3 {
            h.step();
            h.run();
            assert_later_window_order(&h, true);
            let button = h.state().later_button_rect.center();
            click(&mut h, button, batched);
            assert_eq!(h.state().later_window_actions, expected);
            assert_later_window_order(&h, true);
        }
        h.state_mut().later_window_open = false;
        h.run();
        h.get_by_label("取消").click();
        h.run();
        assert_eq!(h.state().last_action, Some(Action::Cancel));
        assert!(h.state().phase.is_none());
    }
}

#[test]
fn image_folder_zip_1224_outside_click_raises_group_above_later_window() {
    for batched in [false, true] {
        for outside in OUTSIDE {
            let mut h = harness();
            h.state_mut().phase = Some(TestPhase::Copying);
            h.run();
            h.state_mut().later_window_open = true;
            h.run();
            assert_later_window_order(&h, true);
            click(&mut h, outside, batched);
            assert_modal_ownership(&h);
            assert_later_window_order(&h, false);
            h.get_by_label("取消").click();
            h.run();
            assert_eq!(h.state().last_action, Some(Action::Cancel));
            assert_eq!(h.state().later_window_actions, 0);
            assert!(h.state().phase.is_none());
        }
    }
}

#[test]
fn image_folder_zip_1224_reopen_preserves_ownership_without_outside_click() {
    for batched in [false, true] {
        for outside in OUTSIDE {
            let mut h = harness();
            h.state_mut().phase = Some(TestPhase::Result);
            h.run();
            click(&mut h, outside, batched);
            h.get_by_label("閉じる").click();
            h.run();
            assert_eq!(h.state().last_action, Some(Action::Close));
            assert!(h.state().phase.is_none());
            for _ in 0..3 {
                h.step();
            }
            h.run();
            h.state_mut().last_action = None;
            h.state_mut().phase = Some(TestPhase::Confirm);
            h.run();
            assert_modal_ownership(&h);
            h.get_by_label("取消").click();
            h.run();
            assert_eq!(h.state().last_action, Some(Action::Cancel));
            assert!(h.state().phase.is_none());
        }
    }
}
