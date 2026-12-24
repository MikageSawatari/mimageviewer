//! A helper-managed single-line editor with history and search-input clearing.
//!
//! The caller owns the entries and submission. A `Pick` result replaces the
//! caller's ordinary Enter handling and must use its normal submit/claim path.
//! Clearing keeps the editor active and returns an exclusive edit gesture.

use egui::emath::GuiRounding as _;
use egui::widgets::text_edit::TextEditOutput;
use egui::{Context, Id, Key};

/// Width of the history atom, excluding TextEdit's gap before the suffix.
pub const SUFFIX_WIDTH: f32 = 22.0;
pub(crate) const BREADCRUMB_SUFFIX_WIDTH: f32 =
    crate::ui_main::address_breadcrumb::ARROW_CELL_WIDTH;

/// Additional field width needed to preserve the editor's existing text width.
pub fn reserved_width(ui: &egui::Ui) -> f32 {
    SUFFIX_WIDTH + ui.spacing().icon_spacing
}

#[derive(Clone, Copy)]
pub(crate) struct HistoryFieldOptions {
    pub visible: bool,
    /// Search-only editing affordance; location fields keep their existing suffix.
    pub clear_input: bool,
    /// Disables only the history affordance, leaving the editor usable.
    pub availability: Result<(), &'static str>,
    pub tooltip: &'static str,
    pub min_popup_width: Option<f32>,
    pub monospace: bool,
    /// Derived from the caller's existing viewport/widget focus reservation.
    pub focus_pending: bool,
}

impl Default for HistoryFieldOptions {
    fn default() -> Self {
        Self {
            visible: true,
            clear_input: false,
            availability: Ok(()),
            tooltip: "入力履歴",
            min_popup_width: None,
            monospace: false,
            focus_pending: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum HistoryFieldAction {
    #[default]
    None,
    Pick(usize),
    Delete(usize),
    Submit,
    ClearInput,
}

pub(crate) struct HistoryFieldOutput {
    pub text: TextEditOutput,
    pub action: HistoryFieldAction,
    pub focus_requested: bool,
    /// Press, hold and release belong to editing, never submission or departure.
    pub clear_interacting: bool,
}

#[derive(Clone, Copy, Default)]
struct HistoryButtonState {
    highlight: Option<usize>,
    drawn_pass: u64,
}

/// Section 1.999's history menu has its own ID, separate from field context menus.
pub(crate) fn breadcrumb_popup_id(owner: Id) -> Id {
    owner.with("address_breadcrumb_history_popup")
}

/// History affordance for a compound location field without an active editor.
/// Opening it keeps the breadcrumbs visible; choosing a row uses the caller's
/// usual recent-folder navigation, rather than activating text editing.
pub(crate) fn show_button(
    ui: &mut egui::Ui,
    owner: Id,
    entries: &[String],
    options: HistoryFieldOptions,
) -> HistoryFieldAction {
    if !options.visible {
        return HistoryFieldAction::None;
    }
    let mut action = HistoryFieldAction::None;
    let state_key = owner.with("breadcrumb_history_highlight");
    let config = crate::ui_main::address_breadcrumb::menu_config(ui);
    let response = ui
        .push_id(owner.with("breadcrumb_history"), |ui| {
            ui.add_enabled_ui(options.availability.is_ok(), |ui| {
                let (_, response) = ui.allocate_exact_size(
                    egui::vec2(
                        BREADCRUMB_SUFFIX_WIDTH,
                        crate::ui_main::address_breadcrumb::strip_height(ui),
                    ),
                    egui::Sense::click(),
                );
                let _ = crate::ui_main::address_breadcrumb::show_owned_menu(
                    egui::Popup::menu(&response)
                        .id(breadcrumb_popup_id(owner))
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .style(config.style),
                    |ui| {
                        let mut state = ui
                            .ctx()
                            .data(|data| data.get_temp::<HistoryButtonState>(state_key))
                            .filter(|state| {
                                state.drawn_pass.saturating_add(1) >= ui.ctx().cumulative_pass_nr()
                            })
                            .unwrap_or_default();
                        state.drawn_pass = ui.ctx().cumulative_pass_nr();
                        let mut moved = false;
                        for key in [Key::ArrowDown, Key::ArrowUp] {
                            if plain_key(ui.ctx(), key)
                                && !crate::ime_focus::ime_input_active(ui.ctx())
                            {
                                consume_key(ui.ctx(), key);
                                ui.memory_mut(|memory| {
                                    memory.move_focus(egui::FocusDirection::None)
                                });
                                moved = true;
                                state.highlight = if entries.is_empty() {
                                    None
                                } else {
                                    Some(match (state.highlight, key) {
                                        (Some(row), Key::ArrowDown) => {
                                            (row + 1).min(entries.len() - 1)
                                        }
                                        (Some(row), _) => row.saturating_sub(1),
                                        (None, _) => 0,
                                    })
                                };
                            }
                        }
                        let entered = plain_key(ui.ctx(), Key::Enter)
                            && !crate::ime_focus::ime_input_active(ui.ctx());
                        if entered {
                            consume_key(ui.ctx(), Key::Enter);
                            action = state
                                .highlight
                                .map_or(HistoryFieldAction::None, HistoryFieldAction::Pick);
                            ui.close();
                        }
                        if let Some(width) = options.min_popup_width {
                            ui.set_min_width(
                                width.min(ui.ctx().content_rect().width() - 24.0).max(0.0),
                            );
                        }
                        let row_text = if options.monospace {
                            egui::RichText::new("").monospace()
                        } else {
                            egui::RichText::new("")
                        };
                        let row_height = crate::ui_main::address_breadcrumb::menu_row_height(
                            ui,
                            row_text.into(),
                        );
                        let max_height =
                            crate::ui_main::address_breadcrumb::menu_height_below_anchor(
                                ui,
                                response.interact_rect.bottom(),
                            );
                        let output = crate::ui_main::address_breadcrumb::menu_scroll_area(
                            ui,
                            entries.len(),
                            row_height,
                            max_height,
                        )
                        .show(ui, |ui| {
                            let mut row_ids = Vec::with_capacity(entries.len());
                            if entries.is_empty() {
                                ui.weak("履歴はありません");
                            }
                            for (index, entry) in entries.iter().enumerate() {
                                let (response, row_action) = history_row(
                                    ui,
                                    owner,
                                    index,
                                    entry,
                                    options.monospace,
                                    state.highlight == Some(index),
                                    egui::vec2(0.0, row_height),
                                );
                                row_ids.push(response.id);
                                if moved && state.highlight == Some(index) {
                                    response.request_focus();
                                    response.scroll_to_me(None);
                                }
                                if !entered && action == HistoryFieldAction::None {
                                    match row_action {
                                        HistoryFieldAction::Pick(_) => {
                                            action = row_action;
                                            ui.close();
                                        }
                                        HistoryFieldAction::Delete(index) => {
                                            action = row_action;
                                            state.highlight = highlight_after_delete(
                                                state.highlight,
                                                index,
                                                entries.len(),
                                            );
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            if matches!(action, HistoryFieldAction::Delete(_)) {
                                if let Some(id) = state.highlight.and_then(|row| row_ids.get(row)) {
                                    ui.memory_mut(|memory| memory.request_focus(*id));
                                }
                            }
                        });
                        crate::ui_main::address_breadcrumb::record_menu_scroll(
                            ui, row_height, 0, &output,
                        );
                        #[cfg(test)]
                        ui.ctx().data_mut(|data| {
                            data.insert_temp(
                                owner.with("breadcrumb_history_scroll_test"),
                                (
                                    output.state.clamped_offset().y,
                                    output.inner_rect,
                                    row_height + ui.spacing().item_spacing.y,
                                ),
                            )
                        });
                        ui.ctx().data_mut(|data| data.insert_temp(state_key, state));
                        consume_wheel(ui.ctx());
                    },
                );
                let open = egui::Popup::is_id_open(ui.ctx(), breadcrumb_popup_id(owner));
                // The edit region already paints the shared left rule.
                crate::ui_main::address_breadcrumb::paint_strip_cell(
                    ui, &response, open, true, true,
                );
                crate::ui_main::address_breadcrumb::paint_triangle(
                    ui,
                    response.rect.center(),
                    true,
                    crate::ui_main::address_breadcrumb::cell_text_color(ui, &response, open),
                );
                response
            })
            .inner
        })
        .inner;
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            options.availability.is_ok() && ui.is_enabled(),
            "入力履歴",
        )
    });
    let arrow_key = arrow_rect_key(ui.ctx().viewport_id(), owner);
    let is_open = egui::Popup::is_id_open(ui.ctx(), breadcrumb_popup_id(owner));
    ui.ctx().data_mut(|data| {
        data.insert_temp(arrow_key, response.rect);
        if !is_open {
            data.remove::<HistoryButtonState>(state_key);
        }
    });
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(options.tooltip)
        .on_disabled_hover_text(options.availability.err().unwrap_or(options.tooltip));
    action
}

#[cfg(test)]
mod breadcrumb_button_tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    struct MenuFixture {
        entries: Vec<String>,
        actions: Vec<HistoryFieldAction>,
    }

    fn menu_owner() -> Id {
        Id::unique("delete_history_menu_test")
    }

    fn menu_harness() -> Harness<'static, MenuFixture> {
        let mut h = crate::test_ui::builder()
            .with_size(egui::vec2(800.0, 360.0))
            .with_context_setup(|ctx| {
                crate::ime_focus::install_ime_input_policy(ctx);
                crate::ui_fonts::configure_fonts(ctx);
            })
            .build_ui_state(
                |ui, fixture: &mut MenuFixture| {
                    let action =
                        show_button(ui, menu_owner(), &fixture.entries, Default::default());
                    if action != HistoryFieldAction::None {
                        fixture.actions.push(action);
                        if let HistoryFieldAction::Delete(index) = action {
                            fixture.entries.remove(index);
                        }
                    }
                    ui.add_space(120.0);
                    let _ = ui.button("Outside");
                },
                MenuFixture {
                    entries: vec!["first".into(), "second".into(), "third".into()],
                    actions: Vec::new(),
                },
            );
        h.run_steps(3);
        h.get_by_label("入力履歴").click();
        h.run_steps(3);
        h
    }

    fn menu_pointer(h: &mut Harness<'_, MenuFixture>, pos: egui::Pos2, pressed: bool) {
        h.input_mut().events.extend([
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }

    #[test]
    fn breadcrumb_history_delete_keeps_menu_and_row_pick_outside_escape_close_it() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for ending in [0, 1, 2] {
            let mut h = menu_harness();
            let (_, _, original_height) = h
                .ctx
                .data(|data| {
                    data.get_temp::<(f32, egui::Rect, f32)>(
                        menu_owner().with("breadcrumb_history_scroll_test"),
                    )
                })
                .unwrap();
            // Menu rows have zero inter-row spacing; the recorded stride is
            // the existing text-plus-padding height, without suffix padding.
            assert_eq!(h.get_by_label("first").rect().height(), original_height);
            let rect = delete_rect_for_test(&h.ctx, menu_owner(), 0).unwrap();
            menu_pointer(&mut h, rect.center(), true);
            h.step();
            menu_pointer(&mut h, rect.center(), false);
            h.step();
            h.run_steps(3);
            assert_eq!(h.state().actions, [HistoryFieldAction::Delete(0)]);
            assert_eq!(h.state().entries, ["second", "third"]);
            assert!(egui::Popup::is_id_open(
                &h.ctx,
                breadcrumb_popup_id(menu_owner())
            ));
            match ending {
                0 => h.get_by_label("second").click(),
                1 => h.get_by_label("Outside").click(),
                _ => h.key_press(Key::Escape),
            }
            h.run_steps(3);
            assert!(!egui::Popup::is_id_open(
                &h.ctx,
                breadcrumb_popup_id(menu_owner())
            ));
            assert_eq!(h.state().actions.len(), if ending == 0 { 2 } else { 1 });
            if ending == 0 {
                assert_eq!(h.state().actions[1], HistoryFieldAction::Pick(0));
            }
        }
    }

    #[test]
    fn breadcrumb_history_boundary_click_uses_press_owner() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for split in [false, true] {
            for press_delete in [false, true] {
                let mut h = menu_harness();
                let rect = delete_rect_for_test(&h.ctx, menu_owner(), 0).unwrap();
                let row = egui::pos2(rect.left() - 1.0, rect.center().y);
                let delete = egui::pos2(rect.left() + 1.0, rect.center().y);
                let (press, release) = if press_delete {
                    (delete, row)
                } else {
                    (row, delete)
                };
                menu_pointer(&mut h, press, true);
                if split {
                    h.step();
                }
                menu_pointer(&mut h, release, false);
                h.step();
                h.run_steps(2);
                assert_eq!(
                    h.state().actions,
                    [if press_delete {
                        HistoryFieldAction::Delete(0)
                    } else {
                        HistoryFieldAction::Pick(0)
                    }]
                );
                assert_eq!(
                    egui::Popup::is_id_open(&h.ctx, breadcrumb_popup_id(menu_owner())),
                    press_delete
                );
            }
        }
    }

    #[test]
    fn breadcrumb_history_boundary_move_in_press_pass_preserves_owner_until_release() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for press_delete in [false, true] {
            let mut h = menu_harness();
            let rect = delete_rect_for_test(&h.ctx, menu_owner(), 0).unwrap();
            let row = egui::pos2(rect.left() - 1.0, rect.center().y);
            let delete = egui::pos2(rect.left() + 1.0, rect.center().y);
            let (press, release) = if press_delete {
                (delete, row)
            } else {
                (row, delete)
            };
            // The first pass ends across the boundary, but ownership must
            // survive from the press position to the next pass's release.
            menu_pointer(&mut h, press, true);
            h.input_mut()
                .events
                .push(egui::Event::PointerMoved(release));
            h.step();
            assert!(h.state().actions.is_empty());
            assert_eq!(h.state().entries, ["first", "second", "third"]);
            assert!(egui::Popup::is_id_open(
                &h.ctx,
                breadcrumb_popup_id(menu_owner())
            ));
            menu_pointer(&mut h, release, false);
            h.step();
            h.run_steps(2);
            assert_eq!(
                h.state().actions,
                [if press_delete {
                    HistoryFieldAction::Delete(0)
                } else {
                    HistoryFieldAction::Pick(0)
                }]
            );
            assert_eq!(h.state().entries.len(), if press_delete { 2 } else { 3 });
            assert_eq!(
                egui::Popup::is_id_open(&h.ctx, breadcrumb_popup_id(menu_owner())),
                press_delete
            );
        }
    }

    #[test]
    fn breadcrumb_history_disabled_delete_does_not_pick_or_close_menu() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for split in [false, true] {
            let mut h = menu_harness();
            h.event(egui::Event::Ime(egui::ImeEvent::Preedit {
                text: "変換".into(),
                active_range_chars: None,
            }));
            h.step();
            assert!(crate::ime_focus::ime_composition_unfinished(&h.ctx));
            let rect = delete_rect_for_test(&h.ctx, menu_owner(), 0).unwrap();
            menu_pointer(&mut h, rect.center(), true);
            if split {
                h.step();
                h.step();
            }
            menu_pointer(&mut h, rect.center(), false);
            h.step();
            h.run_steps(2);
            assert!(h.state().actions.is_empty());
            assert_eq!(h.state().entries.len(), 3);
            assert!(egui::Popup::is_id_open(
                &h.ctx,
                breadcrumb_popup_id(menu_owner())
            ));
        }
    }

    #[test]
    fn breadcrumb_history_enter_wins_over_delete_release_in_same_batch() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for selected in [false, true] {
            let mut h = menu_harness();
            if selected {
                h.key_press(Key::ArrowDown);
                h.step();
                h.run_steps(2);
            }
            let rect = delete_rect_for_test(&h.ctx, menu_owner(), 0).unwrap();
            menu_pointer(&mut h, rect.center(), true);
            h.step();
            h.key_press(Key::Enter);
            menu_pointer(&mut h, rect.center(), false);
            h.step();
            h.run_steps(2);
            assert_eq!(h.state().entries.len(), 3);
            assert!(
                !h.state()
                    .actions
                    .iter()
                    .any(|action| matches!(action, HistoryFieldAction::Delete(_)))
            );
            assert_eq!(h.state().actions.len(), usize::from(selected));
            if selected {
                assert_eq!(h.state().actions[0], HistoryFieldAction::Pick(0));
            }
            assert!(!egui::Popup::is_id_open(
                &h.ctx,
                breadcrumb_popup_id(menu_owner())
            ));
        }
    }

    #[test]
    fn breadcrumb_history_delete_moves_keyboard_focus_to_remaining_selection() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = menu_harness();
        for _ in 0..2 {
            h.key_press(Key::ArrowDown);
            h.step();
            h.run_steps(2);
        }
        let rect = delete_rect_for_test(&h.ctx, menu_owner(), 1).unwrap();
        menu_pointer(&mut h, rect.center(), true);
        menu_pointer(&mut h, rect.center(), false);
        h.step();
        h.run_steps(3);
        let state = h
            .ctx
            .data(|data| {
                data.get_temp::<HistoryButtonState>(
                    menu_owner().with("breadcrumb_history_highlight"),
                )
            })
            .unwrap();
        assert_eq!(state.highlight, Some(1));
        let focused = h.ctx.memory(|memory| memory.focused()).unwrap();
        let row = h.ctx.read_response(focused).unwrap();
        assert_eq!(row.rect, h.get_by_label("third").rect());
    }

    #[test]
    fn breadcrumb_history_hover_uses_pointing_hand_cursor() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let owner = Id::unique("breadcrumb_history_hover_cursor");
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui(move |ui| {
                show_button(ui, owner, &[], HistoryFieldOptions::default());
            });
        h.run_steps(3);
        h.hover_at(h.get_by_label("入力履歴").rect().center());
        h.step();
        assert_eq!(
            h.output().platform_output.cursor_icon,
            egui::CursorIcon::PointingHand
        );
    }

    #[test]
    fn breadcrumb_history_line_wheel_cancels_pending_reveal_animation() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let owner = Id::unique("breadcrumb_history_wheel_reveal_test");
        let entries: Vec<_> = (0..300).map(|row| format!("history {row:03}")).collect();
        let mut h = crate::test_ui::builder()
            .with_size(egui::vec2(800.0, 360.0))
            .with_context_setup(|ctx| {
                crate::ime_focus::install_ime_input_policy(ctx);
                crate::ui_fonts::configure_fonts(ctx);
            })
            .build_ui(move |ui| {
                show_button(ui, owner, &entries, HistoryFieldOptions::default());
            });
        h.get_by_label("入力履歴").click();
        h.run_steps(3);
        h.ctx
            .plugin::<crate::ui_main::address_breadcrumb::MenuWheelInput>()
            .lock()
            .lines_override = Some(3);
        for _ in 0..40 {
            h.key_press(Key::ArrowDown);
            h.step();
        }
        let scroll = |h: &Harness<'_, ()>| -> (f32, egui::Rect, f32) {
            h.ctx
                .data(|data| data.get_temp(owner.with("breadcrumb_history_scroll_test")))
                .unwrap()
        };
        h.hover_at(scroll(&h).1.center());
        h.step();
        let (before, _, stride) = scroll(&h);
        assert!(
            before > 0.0,
            "keyboard must actually have scrolled the menu"
        );
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, -1.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        h.step();
        let expected = before + 3.0 * stride;
        assert!((scroll(&h).0 - expected).abs() < 0.02);
        h.run_steps(45);
        assert!(
            (scroll(&h).0 - expected).abs() < 0.02,
            "a previous reveal animation must not pull back the explicit wheel offset"
        );
    }

    #[test]
    fn breadcrumb_history_wheel_uses_os_rows_or_page_and_preserves_points() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for (unit, lines) in [
            (egui::MouseWheelUnit::Line, 6),
            (egui::MouseWheelUnit::Line, u32::MAX),
            (egui::MouseWheelUnit::Point, 6),
        ] {
            let owner = Id::unique("breadcrumb_history_wheel_test");
            let entries: Vec<_> = (0..300).map(|row| format!("history {row:03}")).collect();
            let mut h = crate::test_ui::builder()
                .with_size(egui::vec2(800.0, 360.0))
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .build_ui_state(
                    move |ui, wheel_after: &mut bool| {
                        show_button(ui, owner, &entries, HistoryFieldOptions::default());
                        *wheel_after = ui.input(|input| {
                            input.smooth_scroll_delta != egui::Vec2::ZERO
                                || input
                                    .events
                                    .iter()
                                    .any(|event| matches!(event, egui::Event::MouseWheel { .. }))
                        });
                    },
                    false,
                );
            h.get_by_label("入力履歴").click();
            h.run_steps(3);
            h.ctx
                .plugin::<crate::ui_main::address_breadcrumb::MenuWheelInput>()
                .lock()
                .lines_override = Some(lines);
            let scroll = |h: &Harness<'_, bool>| -> (f32, egui::Rect, f32) {
                h.ctx
                    .data(|data| data.get_temp(owner.with("breadcrumb_history_scroll_test")))
                    .unwrap()
            };
            let (before, viewport, stride) = scroll(&h);
            let expected = if unit == egui::MouseWheelUnit::Point {
                1.0
            } else if lines == u32::MAX {
                viewport.height()
            } else {
                lines as f32 * stride
            };
            h.hover_at(viewport.center());
            h.run_steps(3);
            h.event(egui::Event::MouseWheel {
                unit,
                delta: egui::vec2(0.0, -1.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            });
            h.step();
            if unit == egui::MouseWheelUnit::Line {
                assert!(
                    (scroll(&h).0 - before - expected).abs() < 0.02,
                    "history Line movement must be immediate"
                );
            }
            h.run_steps(45);
            assert!((scroll(&h).0 - before - expected).abs() < 0.02);
            assert!(!h.state());
        }
    }

    #[test]
    fn breadcrumb_history_ready_in_short_window_stays_below_bar_for_eight_passes() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let owner = Id::unique("breadcrumb_history_ready_short_window");
        let entries: Vec<_> = (0..60).map(|row| format!("history {row:03}")).collect();
        let mut h = crate::test_ui::builder()
            .with_size(egui::vec2(800.0, 360.0))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui(move |ui| {
                show_button(ui, owner, &entries, HistoryFieldOptions::default());
            });
        h.ctx.global_style_mut(|style| style.animation_time = 0.0);
        h.run_steps(3);
        h.get_by_label("入力履歴").click();
        h.event(egui::Event::PointerGone);
        h.run_steps(8);
        assert!(h.query_by_label("history 000").is_some());
        assert_history_menu_is_stable(&mut h, owner);
        let before = h.get_by_role(egui::accesskit::Role::ScrollBar).rect();
        h.set_size(egui::vec2(500.0, 240.0));
        h.run_steps(8);
        assert!(
            h.get_by_role(egui::accesskit::Role::ScrollBar)
                .rect()
                .height()
                < before.height()
        );
        assert_history_menu_is_stable(&mut h, owner);
    }

    fn assert_history_menu_is_stable(h: &mut Harness<'_, ()>, owner: Id) {
        let popup = breadcrumb_popup_id(owner);
        let initial_area = egui::AreaState::load(&h.ctx, popup).unwrap().rect();
        let initial_viewport = h.get_by_role(egui::accesskit::Role::ScrollBar).rect();
        for _ in 0..8 {
            h.run_steps(1);
            let bounds = h.ctx.content_rect();
            let tolerance = 1.0 / h.ctx.pixels_per_point();
            let frame = egui::Frame::popup(&h.ctx.global_style()).total_margin();
            let bar_bottom = h.get_by_label("入力履歴").rect().bottom();
            let area = egui::AreaState::load(&h.ctx, popup).unwrap().rect();
            let viewport = h.get_by_role(egui::accesskit::Role::ScrollBar).rect();
            assert!(egui::Popup::is_id_open(&h.ctx, popup));
            assert!(
                area.top() >= bar_bottom - tolerance,
                "history must not cover the bar: {area:?}"
            );
            assert!((area.top() - bar_bottom).abs() <= tolerance);
            assert!((viewport.top() - bar_bottom - frame.top).abs() <= tolerance);
            assert!(viewport.bottom() <= bounds.bottom() - frame.bottom + tolerance);
            assert!((viewport.bottom() + frame.bottom - bounds.bottom()).abs() <= tolerance);
            assert!(bounds.expand(tolerance).contains_rect(area));
            assert_eq!(area, initial_area);
            assert_eq!(viewport, initial_viewport);
            assert!(
                !h.ctx.has_requested_repaint(),
                "settled history must stop repainting"
            );
        }
    }

    #[test]
    fn breadcrumb_history_many_rows_in_tall_window_reaches_max_height() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let owner = Id::unique("breadcrumb_history_height_test");
        let entries: Vec<_> = (0..60).map(|row| format!("history {row:03}")).collect();
        let mut h = crate::test_ui::builder()
            .with_size(egui::vec2(800.0, 1000.0))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui(move |ui| {
                show_button(ui, owner, &entries, HistoryFieldOptions::default());
            });
        h.run_steps(3);
        h.get_by_label("入力履歴").click();
        h.run_steps(5);
        assert!(egui::Popup::is_id_open(&h.ctx, breadcrumb_popup_id(owner)));
        // ScrollArea uses inner_rect's entire y range for the vertical bar's
        // interaction/accessibility rect (no custom scroll_bar_rect here).
        // This measures the real viewport without adding a production hook.
        let viewport = h.get_by_role(egui::accesskit::Role::ScrollBar).rect();
        let frame_bottom = egui::Frame::popup(&h.ctx.global_style())
            .total_margin()
            .bottom;
        let expected = h.ctx.content_rect().bottom() - viewport.top() - frame_bottom;
        assert!(expected > h.ctx.global_style().spacing.default_area_size.y);
        let viewport_height = viewport.height();
        assert!(
            (viewport_height - expected).abs() <= 1.0 / h.ctx.pixels_per_point(),
            "history viewport={viewport_height}, expected={expected}",
        );
    }

    #[test]
    fn breadcrumb_history_keyboard_stops_at_ends_and_enter_selects() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let owner = Id::unique("breadcrumb_history_test");
        let mut h = crate::test_ui::builder()
            .with_size(egui::vec2(800.0, 360.0))
            .with_context_setup(|ctx| {
                crate::ime_focus::install_ime_input_policy(ctx);
                crate::ui_fonts::configure_fonts(ctx);
            })
            .build_ui_state(
                move |ui, picked: &mut Option<usize>| {
                    let choice = show_button(
                        ui,
                        owner,
                        &["first".into(), "second".into()],
                        HistoryFieldOptions::default(),
                    );
                    if let HistoryFieldAction::Pick(index) = choice {
                        *picked = Some(index);
                    }
                },
                None,
            );
        h.run();
        h.get_by_label("入力履歴").click();
        h.run_steps(3);
        let highlighted = |ctx: &Context| {
            ctx.data(|data| {
                data.get_temp::<HistoryButtonState>(owner.with("breadcrumb_history_highlight"))
                    .unwrap()
                    .highlight
            })
        };
        for key in [Key::ArrowDown, Key::ArrowUp, Key::ArrowUp] {
            h.key_press(key);
            h.step();
            h.run_steps(2);
            assert_eq!(highlighted(&h.ctx), Some(0));
        }
        for key in [Key::ArrowDown, Key::ArrowDown, Key::ArrowDown] {
            h.key_press(key);
            h.step();
            h.run_steps(2);
            assert_eq!(highlighted(&h.ctx), Some(1));
        }
        h.key_press(Key::Enter);
        h.step();
        h.run_steps(2);
        assert_eq!(*h.state(), Some(1));
        assert!(!egui::Popup::is_any_open(&h.ctx));
        assert!(egui_ime::focused_text_input(&h.ctx).is_none());
    }
}

#[derive(Clone, Copy)]
struct HistoryPopupState {
    owner: Id,
    highlight: Option<usize>,
    drawn_pass: u64,
}

fn state_id(ctx: &Context) -> Id {
    Id::unique(("history_field_popup", ctx.viewport_id()))
}

fn popup_id(owner: Id) -> Id {
    owner.with("history_field_popup_area")
}

fn arrow_rect_key(viewport: egui::ViewportId, owner: Id) -> Id {
    owner.with(("history_field_arrow_rect", viewport))
}

#[derive(Clone, Copy)]
struct ClearButton {
    id: Id,
    #[cfg(test)]
    rect: egui::Rect,
}

fn clear_button_key(viewport: egui::ViewportId, owner: Id) -> Id {
    owner.with(("search_field_clear_button", viewport))
}

/// Share egui's actual suffix-button ownership with pre-layout focus routing.
/// Geometry alone must not claim a press on a foreground history row.
pub(crate) fn clear_interaction_for(ctx: &Context, owner: Id) -> bool {
    if crate::ime_focus::ime_composition_unfinished(ctx) {
        return false;
    }
    let viewport = ctx.viewport_id();
    let Some(button) =
        ctx.data(|data| data.get_temp::<ClearButton>(clear_button_key(viewport, owner)))
    else {
        return false;
    };
    let Some(response) = ctx.read_response(button.id).filter(egui::Response::enabled) else {
        return false;
    };
    // Edge owners include releases whose click was cancelled; the live Response
    // owns held input. Both are computed by egui with its layer/modal hit test.
    ctx.pointer_button_targets()
        .iter()
        .any(|(_, pointer_button, _, target, eligible)| {
            *pointer_button == egui::PointerButton::Primary
                && *target == Some(button.id)
                && *eligible
        })
        || (response.is_pointer_button_down_on() && ctx.input(|input| input.pointer.primary_down()))
}

#[cfg(test)]
pub(crate) fn arrow_rect_for_test(ctx: &Context, owner: Id) -> egui::Rect {
    let key = arrow_rect_key(ctx.viewport_id(), owner);
    ctx.data(|data| data.get_temp(key)).unwrap()
}

#[cfg(test)]
pub(crate) fn clear_rect_for_test(ctx: &Context, owner: Id) -> Option<egui::Rect> {
    let viewport = ctx.viewport_id();
    ctx.data(|data| {
        data.get_temp::<ClearButton>(clear_button_key(viewport, owner))
            .map(|button| button.rect)
    })
}

fn state(ctx: &Context) -> Option<HistoryPopupState> {
    let id = state_id(ctx);
    ctx.data(|data| data.get_temp(id))
}

fn store(ctx: &Context, state: HistoryPopupState) {
    let id = state_id(ctx);
    ctx.data_mut(|data| {
        data.insert_temp(id, state);
    });
}

pub(crate) fn close(ctx: &Context) {
    let id = state_id(ctx);
    ctx.data_mut(|data| {
        data.remove::<HistoryPopupState>(id);
    });
}

pub(crate) fn is_open_for(ctx: &Context, owner: Id) -> bool {
    state(ctx).is_some_and(|state| {
        state.owner == owner && state.drawn_pass.saturating_add(1) >= ctx.cumulative_pass_nr()
    }) && ctx.input(|input| input.focused)
        && !egui::Popup::is_any_open(ctx)
}

/// The existing App claim protects this history while the helper lands focus.
pub(crate) fn owns_pending_focus(ctx: &Context) -> bool {
    matches!(crate::keyboard_input::cached_keyboard_owner(ctx),
        Some(crate::keyboard_input::KeyboardOwner::TextInput {
            viewport, widget_id, phase: crate::keyboard_input::TextInputPhase::PendingFocus,
        }) if viewport == ctx.viewport_id() && is_open_for(ctx, widget_id))
}

struct SurrenderFocusGuard {
    ctx: Context,
    previous: egui::SurrenderFocusOn,
}

impl Drop for SurrenderFocusGuard {
    fn drop(&mut self) {
        self.ctx.options_mut(|options| {
            options.input_options.surrender_focus_on = self.previous;
        });
    }
}

fn retire(ctx: &Context) {
    if state(ctx).is_some_and(|state| state.drawn_pass.saturating_add(1) < ctx.cumulative_pass_nr())
        || !ctx.input(|input| input.focused)
        || egui::Popup::is_any_open(ctx)
    {
        close(ctx);
    }
}

fn plain_key(ctx: &Context, key: Key) -> bool {
    ctx.input(|input| {
        input.events.iter().any(|event| {
            matches!(event,
        egui::Event::Key { key: pressed, pressed: true, modifiers, .. }
            if *pressed == key && modifiers.is_none())
        })
    })
}

fn consume_key(ctx: &Context, key: Key) {
    crate::keyboard_input::claim_history_key(ctx, key);
}

/// Editing wins over history navigation in an aggregated backend input batch.
/// This only recognizes intent; TextEdit remains the sole text editor.
fn has_edit_intent(ctx: &Context, id: Id) -> bool {
    ctx.input(|input| {
        input.events.iter().any(|event| match event {
            egui::Event::Text(_)
            | egui::Event::Paste(_)
            | egui::Event::Cut
            | egui::Event::Ime(egui::ImeEvent::Commit(_) | egui::ImeEvent::Preedit { .. }) => true,
            egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                matches!(key, Key::Backspace | Key::Delete)
                    || (modifiers.ctrl && matches!(key, Key::H | Key::K | Key::U | Key::W))
                    || (modifiers.command && matches!(key, Key::Z | Key::Y))
            }
            egui::Event::AccessKitActionRequest(request) => {
                request.target_node == id.accesskit_id()
                    && request.action == egui::accesskit::Action::ReplaceSelectedText
            }
            _ => false,
        })
    })
}

/// Run before the App's search Escape capture. A foreground modal owns Escape.
pub(crate) fn take_escape(ctx: &Context, modal: bool) -> bool {
    if !plain_key(ctx, Key::Escape) || crate::ime_focus::ime_input_active(ctx) {
        return false;
    }
    let Some(current) = state(ctx) else {
        return false;
    };
    close(ctx);
    if current.drawn_pass.saturating_add(1) < ctx.cumulative_pass_nr()
        || !ctx.input(|input| input.focused)
        || modal
        || egui::Popup::is_any_open(ctx)
    {
        return false;
    }
    consume_key(ctx, Key::Escape);
    true
}

fn consume_wheel(ctx: &Context) {
    crate::wheel_input::consume_popup_wheel_input(ctx);
}

fn suffix_button_background(
    ui: &egui::Ui,
    response: &egui::Response,
    rect: egui::Rect,
    open: bool,
) -> egui::Shape {
    crate::ui_main::address_breadcrumb::interaction_fill(ui, response, open)
        .map_or(egui::Shape::Noop, |fill| {
            egui::Shape::rect_filled(rect, ui.visuals().widgets.hovered.corner_radius, fill)
        })
}

fn paint_clear_button(ui: &egui::Ui, response: &egui::Response, rect: egui::Rect) {
    let galley = egui::WidgetText::from("×").into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Body,
    );
    // Like address-bar text, center the visible glyph rather than its line box.
    let bounds = if galley.mesh_bounds.is_positive() {
        galley.mesh_bounds
    } else {
        galley.rect
    };
    let pos = (rect.center() - bounds.center().to_vec2()).round_to_pixels(ui.pixels_per_point());
    ui.painter().galley_with_override_text_color(
        pos,
        galley,
        crate::ui_main::address_breadcrumb::cell_text_color(ui, response, false),
    );
}

/// Match ownership per edge, rather than the aggregate Response's final hit.
/// A target is only a witness of capture: cancelled releases are not clicks.
fn owned_primary_click(ctx: &Context, response: &egui::Response) -> bool {
    if !response.enabled() {
        return false;
    }
    let targets = ctx.pointer_button_targets();
    ctx.input(|input| {
        targets
            .iter()
            .filter(|(_, _, pressed, _, _)| !*pressed)
            .zip(
                input
                    .pointer
                    .button_edges()
                    .filter(|edge| !edge.pressed && edge.pos.is_some()),
            )
            .any(|((pos, button, _, target, eligible), edge)| {
                *button == egui::PointerButton::Primary
                    && edge.button == *button
                    && edge.pos == Some(*pos)
                    && edge.click.is_some()
                    && *eligible
                    && *target == Some(response.id)
            })
    })
}

fn highlight_after_delete(highlight: Option<usize>, deleted: usize, len: usize) -> Option<usize> {
    highlight.and_then(|row| {
        if len <= 1 {
            None
        } else if row > deleted {
            Some(row - 1)
        } else {
            Some(row.min(len - 2))
        }
    })
}

fn delete_button_id(owner: Id, index: usize) -> Id {
    owner.with(("history_row_delete", index))
}

#[cfg(test)]
pub(crate) fn delete_rect_for_test(ctx: &Context, owner: Id, index: usize) -> Option<egui::Rect> {
    ctx.viewport(|viewport| {
        viewport
            .this_pass
            .widgets
            .get(delete_button_id(owner, index))
            .or_else(|| {
                viewport
                    .prev_pass
                    .widgets
                    .get(delete_button_id(owner, index))
            })
            .map(|widget| widget.rect)
    })
}

/// The owner supplies values every pass; this renderer only returns a row index.
fn history_row(
    ui: &mut egui::Ui,
    owner: Id,
    index: usize,
    entry: &str,
    monospace: bool,
    selected: bool,
    min_size: egui::Vec2,
) -> (egui::Response, HistoryFieldAction) {
    let text: egui::WidgetText = if monospace {
        egui::RichText::new(entry).monospace().into()
    } else {
        egui::RichText::new(entry).into()
    };
    let content_height = text
        .clone()
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        )
        .size()
        .y;
    let atom_id = egui::IdSalt::new("history_delete_atom");
    // Paint below the selectable, using its full rect even when the suffix
    // owns hover. No delayed hover state is needed for the overlaid button.
    let hover_background = ui.painter().add(egui::Shape::Noop);
    let row = egui::Button::selectable(
        selected,
        (
            text,
            egui::Atom::grow(),
            egui::Atom::custom(atom_id, egui::vec2(SUFFIX_WIDTH, content_height)),
        ),
    )
    .min_size(min_size)
    .truncate()
    .atom_ui(ui);
    if !selected && ui.is_enabled() && ui.rect_contains_pointer(row.response.rect) {
        let visuals = &ui.visuals().widgets.hovered;
        ui.painter().set(
            hover_background,
            egui::Shape::rect_filled(
                row.response.rect,
                visuals.corner_radius,
                visuals.weak_bg_fill,
            ),
        );
    }
    let mut action = HistoryFieldAction::None;
    if let Some(atom_rect) = row.rect(atom_id) {
        let rect = egui::Rect::from_min_max(
            egui::pos2(atom_rect.left(), row.response.rect.top()),
            egui::pos2(atom_rect.right(), row.response.rect.bottom()),
        );
        let enabled = ui.is_enabled() && !crate::ime_focus::ime_composition_unfinished(ui.ctx());
        if ui.is_enabled() && !enabled {
            // egui removes CLICK from disabled widgets during hit testing.
            // Keep this reserved region's pointer ownership separate from the
            // disabled action, so its press cannot fall through to the row.
            // CLICK without FOCUSABLE adds no keyboard/accessibility target.
            let _ = ui.interact(
                rect,
                delete_button_id(owner, index).with("disabled_pointer_owner"),
                egui::Sense::CLICK,
            );
        }
        let mut delete_ui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        if !enabled {
            delete_ui.disable();
        }
        let response = delete_ui
            .interact(rect, delete_button_id(owner, index), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.painter()
            .add(suffix_button_background(ui, &response, rect, false));
        let color = if response.hovered() || response.has_focus() {
            ui.visuals().text_color()
        } else {
            ui.visuals().weak_text_color()
        };
        let mut glyph_ui = delete_ui.new_child(egui::UiBuilder::new().max_rect(rect));
        glyph_ui.visuals_mut().override_text_color = Some(color);
        paint_clear_button(&glyph_ui, &response, rect);
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, "履歴から削除"));
        if enabled
            && (owned_primary_click(ui.ctx(), &response)
                || response.clicked_with_keyboard_or_accessibility())
        {
            action = HistoryFieldAction::Delete(index);
            ui.ctx().request_repaint();
        }
        response
            .on_hover_text("履歴から削除")
            .on_disabled_hover_text("履歴から削除");
    }
    if action == HistoryFieldAction::None
        && (owned_primary_click(ui.ctx(), &row.response)
            || row.response.clicked_with_keyboard_or_accessibility())
    {
        action = HistoryFieldAction::Pick(index);
    }
    (row.response.on_hover_text(entry), action)
}

pub(crate) fn show_singleline(
    ui: &mut egui::Ui,
    text: &mut String,
    focus_request: Option<&mut bool>,
    id: Id,
    entries: &[String],
    options: HistoryFieldOptions,
    configure: impl for<'text> FnOnce(egui::TextEdit<'text>) -> egui::TextEdit<'text>,
) -> HistoryFieldOutput {
    let ctx = ui.ctx().clone();
    retire(&ctx);
    let pass = ctx.cumulative_pass_nr();
    let enabled = ui.is_enabled() && options.visible && options.availability.is_ok();
    let clear_visible = options.clear_input && ui.is_enabled() && !text.is_empty();
    let clear_enabled = clear_visible && !crate::ime_focus::ime_composition_unfinished(&ctx);
    let clear_button_state_id = clear_button_key(ctx.viewport_id(), id);
    let pointer = ctx.pointer_interact_pos();
    let clear_interacting = clear_enabled && clear_interaction_for(&ctx, id);
    if clear_interacting {
        // Own the complete gesture before history navigation or TextEdit can
        // interpret a batched Enter as submission. This never ends the editor.
        close(&ctx);
        consume_key(&ctx, Key::Enter);
    }
    // A different popup owns its input until it closes. Retirement alone must
    // not let the same pass's Down immediately reopen the history beneath it.
    let may_open = enabled && !egui::Popup::is_any_open(&ctx) && ctx.input(|input| input.focused);
    if !enabled && state(&ctx).is_some_and(|state| state.owner == id) {
        close(&ctx);
    }
    let mut current = state(&ctx).filter(|state| state.owner == id);
    if let Some(current) = &mut current {
        current.drawn_pass = pass;
        current.highlight = current.highlight.and_then(|index| {
            if entries.is_empty() {
                None
            } else {
                Some(index.min(entries.len() - 1))
            }
        });
        store(&ctx, *current);
    }
    let was_open = current.is_some();
    let ime_active = crate::ime_focus::ime_input_active(&ctx);
    let outside_pointer = ctx.input(|input| input.pointer.any_pressed())
        && pointer.is_some_and(|pos| {
            // read_response calls get_response, which can surrender focus on
            // an aggregated press+release before the popup's focus guard runs.
            !ctx.viewport(|viewport| {
                viewport
                    .this_pass
                    .widgets
                    .get(id)
                    .filter(|widget| widget.rect.is_positive() && widget.rect.is_finite())
                    .or_else(|| viewport.prev_pass.widgets.get(id))
                    .is_some_and(|widget| widget.rect.contains(pos))
            }) && ctx.layer_id_at(pos)
                != Some(egui::LayerId::new(egui::Order::Foreground, popup_id(id)))
        });
    let requesting_focus = options.focus_pending
        && enabled
        && !outside_pointer
        && crate::ime_focus::activate_reserved_focus(ui, id);
    let pending_enter =
        requesting_focus && !clear_interacting && !ime_active && plain_key(&ctx, Key::Enter);
    let editing = !ime_active && has_edit_intent(&ctx, id);
    if editing && current.is_some() {
        close(&ctx);
        current = None;
    }
    let mut picked = None;
    let mut moved_highlight = false;
    let has_focus = ctx.memory(|memory| memory.has_focus(id));
    let mut request = focus_request.is_some_and(std::mem::take) && !requesting_focus;
    if may_open && has_focus && !ime_active && !editing && !clear_interacting {
        if plain_key(&ctx, Key::ArrowDown) {
            consume_key(&ctx, Key::ArrowDown);
            moved_highlight = true;
            let highlight = if entries.is_empty() {
                None
            } else {
                Some(
                    current
                        .and_then(|state| state.highlight)
                        .map_or(0, |index| (index + 1).min(entries.len() - 1)),
                )
            };
            current = Some(HistoryPopupState {
                owner: id,
                highlight,
                drawn_pass: pass,
            });
            store(&ctx, current.unwrap());
        }
        if let Some(mut open) = current {
            if plain_key(&ctx, Key::ArrowUp) {
                consume_key(&ctx, Key::ArrowUp);
                moved_highlight = true;
                open.highlight = if entries.is_empty() {
                    None
                } else {
                    Some(open.highlight.unwrap_or(0).saturating_sub(1))
                };
                current = Some(open);
                store(&ctx, open);
            }
            if plain_key(&ctx, Key::Enter) {
                picked = open.highlight;
                if picked.is_some() {
                    consume_key(&ctx, Key::Enter);
                }
                current = None;
                close(&ctx);
            }
        }
    }

    let arrow_rect_id = arrow_rect_key(ctx.viewport_id(), id);
    let pointer_on_arrow = options.visible
        && pointer.is_some_and(|pos| {
            ctx.data(|data| data.get_temp::<egui::Rect>(arrow_rect_id))
                .is_some_and(|rect| rect.contains(pos))
        });
    let pointer_on_popup = current.is_some()
        && pointer.and_then(|pos| ctx.layer_id_at(pos))
            == Some(egui::LayerId::new(egui::Order::Foreground, popup_id(id)));
    let surrender = (pointer_on_arrow || pointer_on_popup || clear_interacting).then(|| {
        let previous = ctx.options(|options| options.input_options.surrender_focus_on);
        ctx.options_mut(|options| {
            options.input_options.surrender_focus_on = egui::SurrenderFocusOn::Never
        });
        SurrenderFocusGuard {
            ctx: ctx.clone(),
            previous,
        }
    });
    let atom_id = egui::IdSalt::new("history_field_arrow");
    let clear_atom_id = egui::IdSalt::new("search_field_clear");
    let arrow_size = egui::vec2(SUFFIX_WIDTH, ui.text_style_height(&egui::TextStyle::Body));
    let mut suffix = egui::Atoms::default();
    if clear_visible {
        suffix.push_right(egui::Atom::custom(clear_atom_id, arrow_size));
    }
    if options.visible {
        suffix.push_right(egui::Atom::custom(atom_id, arrow_size));
    }
    let mut output = crate::ime_focus::show_singleline(ui, text, Some(&mut request), |edit| {
        let edit = configure(edit).id(id);
        if clear_visible || options.visible {
            edit.suffix(suffix)
        } else {
            edit
        }
    });
    drop(surrender);
    let mut clear_clicked = false;
    if let Some(rect) = output
        .response
        .rect(clear_atom_id)
        .filter(|_| clear_visible)
    {
        // TextEdit's suffix already owns this space. A normal push_id scope
        // starts at the parent's next item and adds an unmeasured item gap.
        let mut clear_ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(id.with("clear_input"))
                .max_rect(rect),
        );
        clear_ui.spacing_mut().button_padding = egui::Vec2::ZERO;
        // Keep Button's interaction and explicit accessibility label; paint the
        // glyph ourselves so its visible bounds are centered in the suffix.
        let background = ui.painter().add(egui::Shape::Noop);
        let response = clear_ui
            .add_enabled(
                clear_enabled,
                egui::Button::new("").frame(false).min_size(rect.size()),
            )
            // TextEdit set its Text cursor above; the suffix owns the last write.
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.painter().set(
            background,
            suffix_button_background(ui, &response, rect, false),
        );
        paint_clear_button(ui, &response, rect);
        ctx.data_mut(|data| {
            data.insert_temp(
                clear_button_state_id,
                ClearButton {
                    id: response.id,
                    #[cfg(test)]
                    rect,
                },
            );
        });
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, clear_enabled, "入力を消す")
        });
        clear_clicked = response.clicked();
        response
            .on_hover_text("入力を消す")
            .on_disabled_hover_text("入力を消す");
    } else {
        ctx.data_mut(|data| data.remove::<ClearButton>(clear_button_state_id));
    }
    if clear_interacting || clear_clicked {
        picked = None;
        current = None;
        close(&ctx);
        crate::ime_focus::request_singleline_focus(&output.response);
    }
    if clear_clicked {
        text.clear();
        let range = egui::text::CCursorRange::one(egui::text::CCursor::new(0));
        output.state.cursor.set_char_range(Some(range));
        output.state.clone().store(&ctx, id);
        output.cursor_range = Some(range);
        output.response.mark_changed();
    }
    // lost_focus only covers prior passes, not acquisition and submit in one pass.
    let submit_requested = pending_enter
        && !clear_interacting
        && !clear_clicked
        && picked.is_none()
        && !output.response.has_focus();

    let mut arrow_clicked = false;
    let mut focus_requested = false;
    let mut arrow_background = None;
    if let Some(rect) = output.response.rect(atom_id).filter(|_| options.visible) {
        ctx.data_mut(|data| data.insert_temp(arrow_rect_id, rect));
        let background = ui.painter().add(egui::Shape::Noop);
        let response = ui
            .scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                ui.spacing_mut().button_padding = egui::Vec2::ZERO;
                ui.add_enabled(
                    enabled,
                    egui::Button::new("").frame(false).min_size(rect.size()),
                )
            })
            .inner
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, "入力履歴"));
        arrow_clicked = response.clicked() && may_open && !clear_interacting && !clear_clicked;
        arrow_background = Some((background, rect, response.clone()));
        response
            .on_hover_text(options.tooltip)
            .on_disabled_hover_text(options.availability.err().unwrap_or(options.tooltip));
    } else {
        ctx.data_mut(|data| {
            data.remove::<egui::Rect>(arrow_rect_id);
        });
    }
    if arrow_clicked {
        if current.is_some() {
            current = None;
            close(&ctx);
        } else {
            let open = HistoryPopupState {
                owner: id,
                highlight: None,
                drawn_pass: pass,
            };
            current = Some(open);
            store(&ctx, open);
            if !output.response.has_focus() {
                focus_requested = true;
                ctx.request_repaint();
            }
        }
    }
    if (output.response.changed() && !ime_active)
        || (!output.response.has_focus() && !arrow_clicked && !requesting_focus)
    {
        current = None;
        if state(&ctx).is_some_and(|state| state.owner == id) {
            close(&ctx);
        }
    }

    let mut deleted = None;
    if let Some(mut open) = current {
        let popup_width = options
            .min_popup_width
            .unwrap_or(output.response.rect.width())
            .max(output.response.rect.width());
        let pos = output.response.rect.left_bottom();
        let max_height =
            (ctx.content_rect().bottom() - pos.y - 8.0).max(ui.spacing().interact_size.y);
        let popup_visuals = crate::os_theme::popup_visuals_for_ui(ui);
        let popup_frame = crate::os_theme::popup_frame_with_visuals(&ctx, popup_visuals.clone());
        let popup = egui::Area::new(popup_id(id))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .movable(false)
            .show(&ctx, |ui| {
                if ui.is_sizing_pass() {
                    // Finish measuring, then save an interactive Area in the
                    // next layout pass before accepting the next input frame.
                    ui.ctx().request_discard("measure input history popup");
                }
                *ui.visuals_mut() = popup_visuals;
                popup_frame.show(ui, |ui| {
                    ui.set_width((popup_width - ui.spacing().window_margin.sum().x).max(0.0));
                    egui::ScrollArea::vertical()
                        .max_height(max_height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            if entries.is_empty() {
                                ui.weak("履歴はありません");
                            }
                            for (index, entry) in entries.iter().enumerate() {
                                let (response, action) = history_row(
                                    ui,
                                    id,
                                    index,
                                    entry,
                                    options.monospace,
                                    open.highlight == Some(index),
                                    egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
                                );
                                match action {
                                    HistoryFieldAction::Pick(index) if deleted.is_none() => {
                                        picked = Some(index)
                                    }
                                    HistoryFieldAction::Delete(index)
                                        if picked.is_none() && deleted.is_none() =>
                                    {
                                        deleted = Some(index);
                                    }
                                    _ => {}
                                }
                                if open.highlight == Some(index) && moved_highlight {
                                    response.scroll_to_me(None);
                                }
                            }
                        });
                });
            });
        if let Some(index) = deleted {
            open.highlight = highlight_after_delete(open.highlight, index, entries.len());
            current = Some(open);
            store(&ctx, open);
        }
        let outside_press = ctx.input(|input| input.pointer.any_pressed())
            && pointer.is_some_and(|pos| {
                !output.response.rect.contains(pos) && !popup.response.rect.contains(pos)
            });
        if picked.is_some() || outside_press {
            close(&ctx);
            current = None;
        }
    }
    if was_open || current.is_some() {
        consume_wheel(&ctx);
    }
    if let Some((background, rect, response)) = arrow_background {
        // Resolve open/close first, then paint the shared geometric arrow over
        // its background. The empty Button still owns input and accessibility.
        ui.painter().set(
            background,
            suffix_button_background(ui, &response, rect, current.is_some()),
        );
        crate::ui_main::address_breadcrumb::paint_triangle(
            ui,
            rect.center(),
            true,
            crate::ui_main::address_breadcrumb::cell_text_color(ui, &response, current.is_some()),
        );
    }
    if current.is_some() && output.response.has_focus() {
        ctx.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                    ..Default::default()
                },
            )
        });
    }
    HistoryFieldOutput {
        text: output,
        action: if clear_clicked {
            HistoryFieldAction::ClearInput
        } else if let Some(index) = deleted {
            HistoryFieldAction::Delete(index)
        } else if let Some(index) = picked {
            HistoryFieldAction::Pick(index)
        } else if submit_requested {
            HistoryFieldAction::Submit
        } else {
            HistoryFieldAction::None
        },
        focus_requested,
        clear_interacting: clear_interacting || clear_clicked,
    }
}

/// Pure renderer shared by the history affordance's closed/open snapshots.
pub fn draw_history_field_snapshot_fixture(ui: &mut egui::Ui, open: bool) {
    let id = Id::unique("history_field_snapshot");
    if open {
        store(
            ui.ctx(),
            HistoryPopupState {
                owner: id,
                highlight: Some(0),
                drawn_pass: ui.ctx().cumulative_pass_nr(),
            },
        );
    }
    let mut text = "旅行".to_owned();
    let mut focus = open;
    show_singleline(
        ui,
        &mut text,
        Some(&mut focus),
        id,
        &["旅行".to_owned(), "青空".to_owned(), "写真集".to_owned()],
        HistoryFieldOptions::default(),
        |edit| edit.desired_width(320.0).hint_text("検索語"),
    );
}

/// Open history with an unselected row, for the delete-hover snapshot.
pub fn draw_history_field_delete_hover_snapshot_fixture(ui: &mut egui::Ui) -> egui::Rect {
    draw_history_field_snapshot_fixture(ui, true);
    ui.ctx().viewport(|viewport| {
        viewport
            .this_pass
            .widgets
            .get(delete_button_id(Id::unique("history_field_snapshot"), 1))
            .map_or(egui::Rect::NOTHING, |widget| widget.rect)
    })
}

/// Closed search field with both suffix buttons, shared by hover snapshots.
/// Returns the clear atom's rect so the snapshot can verify its hover point.
pub fn draw_search_field_suffix_hover_snapshot_fixture(ui: &mut egui::Ui) -> egui::Rect {
    let output = show_singleline(
        ui,
        &mut "旅行".to_owned(),
        None,
        Id::unique("search_field_suffix_hover_snapshot"),
        &["旅行".to_owned(), "青空".to_owned(), "写真集".to_owned()],
        HistoryFieldOptions {
            clear_input: true,
            ..Default::default()
        },
        |edit| edit.desired_width(320.0).hint_text("検索語"),
    );
    output
        .text
        .response
        .rect(egui::IdSalt::new("search_field_clear"))
        .expect("the nonempty search fixture has a clear suffix")
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };

    #[derive(Debug, PartialEq, Eq)]
    struct ClearReleaseObservation {
        enter_before_field: bool,
        owned_before_field: bool,
        field_interacting: bool,
        clear_clicked: bool,
    }

    struct Fixture {
        text: String,
        entries: Vec<String>,
        request_focus: bool,
        show: bool,
        enabled: bool,
        options: HistoryFieldOptions,
        modal: bool,
        picked: Vec<usize>,
        deleted: Vec<String>,
        submitted: usize,
        escapes: usize,
        history_escapes: usize,
        focused: bool,
        rect: egui::Rect,
        wheel_after: bool,
        discard_pick: bool,
        popup_click_focus: Vec<bool>,
        cleared: usize,
        departed: usize,
        clear_releases: Vec<ClearReleaseObservation>,
    }

    fn field_id() -> Id {
        Id::unique("history_test_input")
    }

    fn assert_popup_theme(theme: crate::os_theme::ResolvedTheme, fixed_dark: bool) {
        use crate::{os_theme, settings::TextContrast};

        fn rect_fill(shape: &egui::Shape) -> Option<egui::Color32> {
            match shape {
                // Frame paints a blurred shadow before its actual background.
                egui::Shape::Rect(rect) if rect.blur_width == 0.0 => Some(rect.fill),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(rect_fill),
                _ => None,
            }
        }

        fn entry_text_color(shape: &egui::Shape) -> Option<egui::Color32> {
            match shape {
                egui::Shape::Text(text) if text.galley.job.text == "entry" => {
                    let color = text.galley.job.sections.first()?.format.color;
                    Some(text.override_text_color.unwrap_or(
                        if color == egui::Color32::PLACEHOLDER {
                            text.fallback_color
                        } else {
                            color
                        },
                    ))
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(entry_text_color),
                _ => None,
            }
        }

        for contrast in [TextContrast::Standard, TextContrast::Strong] {
            let ctx = Context::default();
            crate::ime_focus::install_ime_input_policy(&ctx);
            crate::ui_fonts::configure_fonts(&ctx);
            os_theme::apply_resolved_with_contrast(&ctx, theme, contrast);
            let global_style = ctx.global_style();
            let mut painted_fill = None;
            let mut painted_text = None;
            let surface_theme = if fixed_dark {
                os_theme::ResolvedTheme::Dark
            } else {
                theme
            };
            let expected = os_theme::app_visuals(surface_theme, contrast);
            for frame in 0..3 {
                ctx.run_ui(
                    egui::RawInput {
                        // Inspect settled colors after the Area's fade-in.
                        time: Some(frame as f64),
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(440.0, 240.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        if fixed_dark {
                            os_theme::apply_dark_ui(ui);
                        }
                        assert_eq!(ui.visuals().dark_mode, expected.dark_mode);
                        // Toolbar overrides must not become popup background colors.
                        ui.visuals_mut().window_fill = egui::Color32::MAGENTA;
                        ui.visuals_mut().widgets.inactive.weak_bg_fill = egui::Color32::GREEN;
                        store(
                            &ctx,
                            HistoryPopupState {
                                owner: field_id(),
                                highlight: None,
                                drawn_pass: ctx.cumulative_pass_nr(),
                            },
                        );
                        show_singleline(
                            ui,
                            &mut "draft".to_owned(),
                            Some(&mut true),
                            field_id(),
                            &["entry".to_owned()],
                            Default::default(),
                            |edit| edit.desired_width(280.0),
                        );
                        assert!(state(&ctx).is_some());
                        painted_fill = ctx.graphics(|graphics| {
                            graphics
                                .get(egui::LayerId::new(
                                    egui::Order::Foreground,
                                    popup_id(field_id()),
                                ))
                                .and_then(|list| {
                                    list.all_entries().find_map(|entry| rect_fill(&entry.shape))
                                })
                        });
                        painted_text = ctx.graphics(|graphics| {
                            graphics
                                .get(egui::LayerId::new(
                                    egui::Order::Foreground,
                                    popup_id(field_id()),
                                ))
                                .and_then(|list| {
                                    list.all_entries()
                                        .find_map(|entry| entry_text_color(&entry.shape))
                                })
                        });
                        assert_eq!(ctx.global_style(), global_style);
                    },
                )
                .drop_without_applying_deltas();
            }
            assert_eq!(painted_fill, Some(expected.window_fill));
            assert_eq!(
                painted_text,
                Some(expected.widgets.inactive.fg_stroke.color)
            );
        }
    }

    #[test]
    fn history_field_popup_matches_light_surface() {
        assert_popup_theme(crate::os_theme::ResolvedTheme::Light, false);
    }

    #[test]
    fn history_field_popup_matches_dark_surface() {
        assert_popup_theme(crate::os_theme::ResolvedTheme::Dark, false);
    }

    #[test]
    fn history_field_popup_matches_fixed_dark_child_on_light_main() {
        assert_popup_theme(crate::os_theme::ResolvedTheme::Light, true);
    }

    fn harness(focused: bool) -> Harness<'static, Fixture> {
        crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ime_focus::install_ime_input_policy(ctx);
                crate::ui_fonts::configure_fonts(ctx);
            })
            .with_size(egui::vec2(600.0, 320.0))
            .build_ui_state(
                |ui, state: &mut Fixture| {
                    let ctx = ui.ctx().clone();
                    let taken = take_escape(&ctx, state.modal);
                    state.history_escapes += usize::from(taken);
                    if !taken
                        && plain_key(&ctx, Key::Escape)
                        && !crate::ime_focus::ime_input_active(&ctx)
                    {
                        state.escapes += 1;
                    }
                    let enter =
                        plain_key(&ctx, Key::Enter) && !crate::ime_focus::ime_input_active(&ctx);
                    let owned = crate::keyboard_input::text_input_owns_submit(&ctx, field_id());
                    let clear_released = ctx
                        .input(|input| input.pointer.button_released(egui::PointerButton::Primary));
                    let clear_owned_before =
                        clear_released && clear_interaction_for(&ctx, field_id());
                    if state.show {
                        ui.add_enabled_ui(state.enabled, |ui| {
                            let output = show_singleline(
                                ui,
                                &mut state.text,
                                Some(&mut state.request_focus),
                                field_id(),
                                &state.entries,
                                state.options,
                                |edit| edit.desired_width(280.0).hint_text("Search"),
                            );
                            if clear_released {
                                state.clear_releases.push(ClearReleaseObservation {
                                    enter_before_field: enter,
                                    owned_before_field: clear_owned_before,
                                    field_interacting: output.clear_interacting,
                                    clear_clicked: output.action == HistoryFieldAction::ClearInput,
                                });
                            }
                            state.rect = output.text.response.rect;
                            state.request_focus |= output.focus_requested;
                            state.cleared +=
                                usize::from(output.action == HistoryFieldAction::ClearInput);
                            if output.text.response.lost_focus() && !output.clear_interacting {
                                state.departed += 1;
                            }
                            if output.clear_interacting {
                                // Clear is ordinary editing, never a submit terminal.
                            } else if let HistoryFieldAction::Delete(index) = output.action {
                                state.deleted.push(state.entries.remove(index));
                                if state.discard_pick {
                                    ctx.request_discard("exercise delete input re-pass");
                                }
                            } else if let HistoryFieldAction::Pick(index) = output.action {
                                state.picked.push(index);
                                crate::keyboard_input::claim_text_input_submit(&ctx, field_id());
                                if state.discard_pick {
                                    ctx.request_discard("exercise same input re-pass");
                                }
                            } else if output.action == HistoryFieldAction::Submit
                                || owned && enter && output.text.response.lost_focus()
                            {
                                state.submitted += 1;
                                crate::keyboard_input::claim_text_input_submit(&ctx, field_id());
                            }
                        });
                    }
                    state.focused = ctx.memory(|memory| memory.has_focus(field_id()));
                    if ctx
                        .input(|input| input.pointer.any_pressed() || input.pointer.any_released())
                        && super::state(&ctx).is_some()
                    {
                        state.popup_click_focus.push(state.focused);
                    }
                    state.wheel_after = ctx.input(|input| {
                        input.smooth_scroll_delta != egui::Vec2::ZERO
                            || input
                                .events
                                .iter()
                                .any(|event| matches!(event, egui::Event::MouseWheel { .. }))
                    });
                    ui.add_space(200.0);
                    let _ = ui.button("Outside");
                },
                Fixture {
                    text: "draft".into(),
                    entries: vec!["first".into(), "second".into(), "third".into()],
                    request_focus: focused,
                    show: true,
                    enabled: true,
                    options: HistoryFieldOptions::default(),
                    modal: false,
                    picked: Vec::new(),
                    deleted: Vec::new(),
                    submitted: 0,
                    escapes: 0,
                    history_escapes: 0,
                    focused: false,
                    rect: egui::Rect::NOTHING,
                    wheel_after: false,
                    discard_pick: false,
                    popup_click_focus: Vec::new(),
                    cleared: 0,
                    departed: 0,
                    clear_releases: Vec::new(),
                },
            )
    }

    fn key(h: &mut Harness<'_, Fixture>, key: Key) {
        h.key_press(key);
        h.step();
        h.run_steps(2);
    }
    fn popup(h: &Harness<'_, Fixture>) -> Option<HistoryPopupState> {
        state(&h.ctx)
    }

    #[test]
    fn history_row_delete_keeps_popup_draft_and_focus() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for split in [false, true] {
            let mut h = harness(true);
            h.run_steps(3);
            key(&mut h, Key::ArrowDown);
            let rect = delete_rect_for_test(&h.ctx, field_id(), 0).unwrap();
            if split {
                pointer(&mut h, rect.center(), true);
                assert!(h.state().deleted.is_empty());
                pointer(&mut h, rect.center(), false);
            } else {
                queue_click(&mut h, rect.center(), rect.center());
                h.step();
            }
            h.run_steps(3);
            assert_eq!(h.state().deleted, ["first"]);
            assert_eq!(h.state().entries, ["second", "third"]);
            assert!(h.state().picked.is_empty());
            assert_eq!(h.state().submitted, 0);
            assert_eq!(h.state().departed, 0);
            assert_eq!(h.state().text, "draft");
            assert!(h.state().focused);
            assert!(popup(&h).is_some());
        }
    }

    fn queue_click(h: &mut Harness<'_, Fixture>, press: egui::Pos2, release: egui::Pos2) {
        h.input_mut().events.extend([
            egui::Event::PointerMoved(press),
            egui::Event::PointerButton {
                pos: press,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerMoved(release),
            egui::Event::PointerButton {
                pos: release,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }

    #[test]
    fn history_row_boundary_click_uses_press_owner_in_batched_and_split_passes() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for split in [false, true] {
            for press_delete in [false, true] {
                let mut h = harness(true);
                h.run_steps(3);
                key(&mut h, Key::ArrowDown);
                let rect = delete_rect_for_test(&h.ctx, field_id(), 0).unwrap();
                let row = egui::pos2(rect.left() - 1.0, rect.center().y);
                let delete = egui::pos2(rect.left() + 1.0, rect.center().y);
                let (press, release) = if press_delete {
                    (delete, row)
                } else {
                    (row, delete)
                };
                if split {
                    pointer(&mut h, press, true);
                    pointer(&mut h, release, false);
                } else {
                    queue_click(&mut h, press, release);
                    h.step();
                }
                h.run_steps(2);
                assert_eq!(h.state().deleted.len(), usize::from(press_delete));
                assert_eq!(h.state().picked.len(), usize::from(!press_delete));
                assert_eq!(h.state().submitted, 0);
                assert_eq!(popup(&h).is_some(), press_delete);
            }
        }
    }

    #[test]
    fn history_row_boundary_move_in_press_pass_preserves_owner_until_release() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for press_delete in [false, true] {
            let mut h = harness(true);
            h.run_steps(3);
            key(&mut h, Key::ArrowDown);
            let rect = delete_rect_for_test(&h.ctx, field_id(), 0).unwrap();
            let row = egui::pos2(rect.left() - 1.0, rect.center().y);
            let delete = egui::pos2(rect.left() + 1.0, rect.center().y);
            let (press, release) = if press_delete {
                (delete, row)
            } else {
                (row, delete)
            };
            // Queue the boundary crossing before stepping: stepping just
            // after the press would not exercise the carried-owner defect.
            h.input_mut().events.extend([
                egui::Event::PointerMoved(press),
                egui::Event::PointerButton {
                    pos: press,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerMoved(release),
            ]);
            h.step();
            assert!(h.state().deleted.is_empty());
            assert!(h.state().picked.is_empty());
            assert_eq!(h.state().entries, ["first", "second", "third"]);
            assert!(popup(&h).is_some());
            pointer(&mut h, release, false);
            h.run_steps(2);
            if press_delete {
                assert_eq!(h.state().deleted, ["first"]);
                assert!(h.state().picked.is_empty());
                assert_eq!(h.state().entries, ["second", "third"]);
            } else {
                assert!(h.state().deleted.is_empty());
                assert_eq!(h.state().picked, [0]);
                assert_eq!(h.state().entries, ["first", "second", "third"]);
            }
            assert_eq!(h.state().submitted, 0);
            assert_eq!(popup(&h).is_some(), press_delete);
        }
    }

    #[test]
    fn history_row_cancelled_release_does_not_delete_or_pick() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(true);
        h.run_steps(3);
        key(&mut h, Key::ArrowDown);
        let rect = delete_rect_for_test(&h.ctx, field_id(), 0).unwrap();
        pointer(&mut h, rect.center(), true);
        pointer(&mut h, rect.center() - egui::vec2(40.0, 0.0), false);
        assert!(h.state().deleted.is_empty());
        assert!(h.state().picked.is_empty());
        assert!(popup(&h).is_some());
    }

    #[test]
    fn history_row_delete_is_not_replayed_after_discard() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(true);
        h.state_mut().discard_pick = true;
        h.run_steps(3);
        key(&mut h, Key::ArrowDown);
        let rect = delete_rect_for_test(&h.ctx, field_id(), 0).unwrap();
        queue_click(&mut h, rect.center(), rect.center());
        h.step();
        h.run_steps(3);
        assert_eq!(h.state().deleted, ["first"]);
        assert_eq!(h.state().entries.len(), 2);
        assert!(popup(&h).is_some());
    }

    #[test]
    fn history_row_delete_preserves_highlight_and_handles_empty_list() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for (highlight, deleted, expected) in [(1, 0, 0), (1, 1, 1), (2, 2, 1), (0, 2, 0)] {
            let mut h = harness(true);
            h.run_steps(3);
            for _ in 0..=highlight {
                key(&mut h, Key::ArrowDown);
            }
            let rect = delete_rect_for_test(&h.ctx, field_id(), deleted).unwrap();
            queue_click(&mut h, rect.center(), rect.center());
            h.step();
            h.run_steps(2);
            assert_eq!(popup(&h).unwrap().highlight, Some(expected));
        }
        let mut h = harness(true);
        h.state_mut().entries.truncate(1);
        h.run_steps(3);
        key(&mut h, Key::ArrowDown);
        let rect = delete_rect_for_test(&h.ctx, field_id(), 0).unwrap();
        queue_click(&mut h, rect.center(), rect.center());
        h.step();
        h.run_steps(3);
        assert_eq!(popup(&h).unwrap().highlight, None);
        assert!(h.query_by_label("履歴はありません").is_some());
    }

    #[test]
    fn history_row_delete_hover_keeps_row_highlight_and_original_height() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(true);
        h.run_steps(3);
        h.get_by_label("入力履歴").click();
        h.run_steps(3);
        let rect = delete_rect_for_test(&h.ctx, field_id(), 0).unwrap();
        let row = h.get_by_label("first").rect();
        h.hover_at(rect.center());
        h.run_steps(3);
        assert_eq!(
            suffix_background_fill(&h, row),
            Some(h.ctx.global_style().visuals.widgets.hovered.weak_bg_fill)
        );
        assert_eq!(h.get_by_label("first").rect().height(), row.height());
        // Compare the same selectable without a suffix under the same fonts,
        // style and fixed row budget, rather than hardcoding a font metric.
        let mut baseline = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                |ui, height: &mut f32| {
                    *height = ui
                        .add_sized(
                            [280.0, ui.spacing().interact_size.y],
                            egui::Button::selectable(false, ("first", egui::Atom::grow()))
                                .truncate(),
                        )
                        .rect
                        .height();
                },
                0.0,
            );
        baseline.run_steps(3);
        assert_eq!(row.height(), *baseline.state());
    }

    #[test]
    fn history_row_delete_is_disabled_while_ime_composition_is_unfinished() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for split in [false, true] {
            let mut h = harness(true);
            h.run_steps(3);
            key(&mut h, Key::ArrowDown);
            h.event(egui::Event::Ime(egui::ImeEvent::Preedit {
                text: "変換".into(),
                active_range_chars: None,
            }));
            h.step();
            assert!(
                h.get_all_by_label("履歴から削除")
                    .next()
                    .unwrap()
                    .accesskit_node()
                    .is_disabled()
            );
            let rect = delete_rect_for_test(&h.ctx, field_id(), 0).unwrap();
            if split {
                pointer(&mut h, rect.center(), true);
                h.step();
                pointer(&mut h, rect.center(), false);
            } else {
                queue_click(&mut h, rect.center(), rect.center());
                h.step();
            }
            h.run_steps(2);
            assert!(h.state().deleted.is_empty());
            assert!(h.state().picked.is_empty());
            assert_eq!(h.state().submitted, 0);
            assert_eq!(h.state().entries.len(), 3);
            assert!(popup(&h).is_some());
            assert!(h.state().focused);
        }
    }

    #[test]
    fn history_row_disabled_delete_boundary_preserves_press_ownership() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for split in [false, true] {
            for press_delete in [false, true] {
                let mut h = harness(true);
                h.run_steps(3);
                key(&mut h, Key::ArrowDown);
                h.event(egui::Event::Ime(egui::ImeEvent::Preedit {
                    text: "変換".into(),
                    active_range_chars: None,
                }));
                h.step();
                let rect = delete_rect_for_test(&h.ctx, field_id(), 0).unwrap();
                let body = egui::pos2(rect.left() - 1.0, rect.center().y);
                let suffix = egui::pos2(rect.left() + 1.0, rect.center().y);
                let (press, release) = if press_delete {
                    (suffix, body)
                } else {
                    (body, suffix)
                };
                if split {
                    pointer(&mut h, press, true);
                    h.step();
                    pointer(&mut h, release, false);
                } else {
                    queue_click(&mut h, press, release);
                    h.step();
                }
                h.run_steps(2);
                assert!(h.state().deleted.is_empty());
                assert_eq!(h.state().picked.len(), usize::from(!press_delete));
                assert_eq!(popup(&h).is_some(), press_delete);
                assert_eq!(h.state().submitted, 0);
            }
        }
    }

    #[test]
    fn history_row_accessibility_delete_is_exclusive_and_keeps_popup() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(true);
        h.run_steps(3);
        key(&mut h, Key::ArrowDown);
        h.event(egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Click,
                target_node: delete_button_id(field_id(), 1).accesskit_id(),
                target_tree: egui::accesskit::TreeId::ROOT,
                data: None,
            },
        ));
        h.step();
        h.run_steps(2);
        assert_eq!(h.state().deleted, ["second"]);
        assert!(h.state().picked.is_empty());
        assert_eq!(h.state().submitted, 0);
        assert!(popup(&h).is_some());
    }

    fn pointer(h: &mut Harness<'_, Fixture>, pos: egui::Pos2, pressed: bool) {
        h.input_mut().events.extend([
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        h.step();
    }

    fn suffix_background_fill(h: &Harness<'_, Fixture>, rect: egui::Rect) -> Option<egui::Color32> {
        fn find_fill(shape: &egui::Shape, rect: egui::Rect) -> Option<egui::Color32> {
            match shape {
                // Frameless egui Buttons also emit a fully transparent frame.
                egui::Shape::Rect(shape)
                    if shape.rect == rect
                        && shape.blur_width == 0.0
                        && shape.fill != egui::Color32::TRANSPARENT =>
                {
                    Some(shape.fill)
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find_fill(shape, rect)),
                _ => None,
            }
        }
        h.output()
            .shapes
            .iter()
            .find_map(|shape| find_fill(&shape.shape, rect))
    }

    fn suffix_shapes<'a>(h: &'a Harness<'_, Fixture>) -> Vec<&'a egui::Shape> {
        fn flatten<'a>(shape: &'a egui::Shape, result: &mut Vec<&'a egui::Shape>) {
            if let egui::Shape::Vec(shapes) = shape {
                for shape in shapes {
                    flatten(shape, result);
                }
            } else {
                result.push(shape);
            }
        }
        let mut result = Vec::new();
        for shape in &h.output().shapes {
            flatten(&shape.shape, &mut result);
        }
        result
    }

    #[test]
    fn history_field_suffix_marks_are_centered_after_backgrounds() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(true);
        h.state_mut().options.clear_input = true;
        h.run_steps(3);
        let clear = clear_rect_for_test(&h.ctx, field_id()).unwrap();
        let arrow = arrow_rect_for_test(&h.ctx, field_id());
        // Empty Button labels must not shrink their hit/accessibility rects.
        // Button may round its height up past the suffix atom; it must still cover it.
        assert!(h.get_by_label("入力を消す").rect().contains_rect(clear));
        assert!(h.get_by_label("入力履歴").rect().contains_rect(arrow));
        for (target, is_clear) in [(clear, true), (arrow, false)] {
            h.hover_at(target.center());
            h.step();
            let shapes = suffix_shapes(&h);
            let visuals = &h.ctx.global_style().visuals;
            let background = shapes
                .iter()
                .position(|shape| {
                    matches!(shape, egui::Shape::Rect(rect)
                    if rect.rect == target && rect.fill == visuals.widgets.hovered.weak_bg_fill)
                })
                .expect("hover background");
            let (mark_index, bounds) = shapes
                .iter()
                .enumerate()
                .find_map(|(index, shape)| match shape {
                    egui::Shape::Text(text) if is_clear && text.galley.job.text == "×" => {
                        assert_eq!(
                            text.override_text_color,
                            Some(visuals.widgets.hovered.text_color())
                        );
                        Some((index, text.visual_bounding_rect()))
                    }
                    egui::Shape::Path(path) if !is_clear && path.points.len() == 3 => {
                        let bounds = egui::Rect::from_points(&path.points);
                        if target.contains_rect(bounds) {
                            assert!(path.closed);
                            assert_eq!(path.fill, visuals.widgets.hovered.text_color());
                            Some((index, bounds))
                        } else {
                            None
                        }
                    }
                    _ => None,
                })
                .expect("suffix mark");
            assert!(
                background < mark_index,
                "the mark must be painted above its background"
            );
            assert!(bounds.is_positive() && target.contains_rect(bounds));
            let tolerance = 0.5 / h.ctx.pixels_per_point() + f32::EPSILON;
            assert!((bounds.center().x - target.center().x).abs() <= tolerance);
            assert!((bounds.center().y - target.center().y).abs() <= tolerance);
            assert!(!shapes.iter().any(|shape| {
                matches!(shape, egui::Shape::Text(text) if text.galley.job.text == "▼")
            }));
        }
    }

    #[test]
    fn history_field_suffix_hover_cursors_preserve_text_cursor() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(true);
        h.state_mut().options.clear_input = true;
        h.run_steps(3);
        let clear = clear_rect_for_test(&h.ctx, field_id()).unwrap();
        let arrow = h.get_by_label("入力履歴").rect();
        let text = h.state().rect.left_center() + egui::vec2(12.0, 0.0);
        // Return to text between suffix buttons to catch a stale cursor override.
        for (pos, expected) in [
            (clear.center(), egui::CursorIcon::PointingHand),
            (text, egui::CursorIcon::Text),
            (arrow.center(), egui::CursorIcon::PointingHand),
            (text, egui::CursorIcon::Text),
        ] {
            h.hover_at(pos);
            h.step();
            assert_eq!(h.output().platform_output.cursor_icon, expected);
        }
    }

    #[test]
    fn history_field_suffix_backgrounds_follow_hover_and_press() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for clear_target in [true, false] {
            let mut h = harness(true);
            h.state_mut().options.clear_input = true;
            h.run_steps(3);
            let clear = clear_rect_for_test(&h.ctx, field_id()).unwrap();
            let viewport = h.ctx.viewport_id();
            let arrow = h.ctx.data(|data| {
                data.get_temp::<egui::Rect>(arrow_rect_key(viewport, field_id()))
                    .unwrap()
            });
            h.event(egui::Event::PointerGone);
            h.step();
            assert_eq!(suffix_background_fill(&h, clear), None);
            assert_eq!(suffix_background_fill(&h, arrow), None);

            let (target, other) = if clear_target {
                (clear, arrow)
            } else {
                (arrow, clear)
            };
            h.hover_at(target.center());
            h.step();
            assert_eq!(
                suffix_background_fill(&h, target),
                Some(h.ctx.global_style().visuals.widgets.hovered.weak_bg_fill)
            );
            assert_eq!(suffix_background_fill(&h, other), None);

            h.event(egui::Event::PointerGone);
            // egui keeps interact_pos for one pass after PointerGone.
            h.run_steps(2);
            assert_eq!(suffix_background_fill(&h, target), None);
            h.hover_at(target.center());
            h.step();
            pointer(&mut h, target.center(), true);
            assert_eq!(
                suffix_background_fill(&h, target),
                Some(h.ctx.global_style().visuals.widgets.active.weak_bg_fill)
            );
            assert_eq!(suffix_background_fill(&h, other), None);
        }
    }

    #[test]
    fn history_field_open_arrow_keeps_hover_background_until_closed() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(true);
        h.state_mut().options.clear_input = true;
        h.run_steps(3);
        let viewport = h.ctx.viewport_id();
        let arrow = h.ctx.data(|data| {
            data.get_temp::<egui::Rect>(arrow_rect_key(viewport, field_id()))
                .unwrap()
        });
        let clear = clear_rect_for_test(&h.ctx, field_id()).unwrap();
        key(&mut h, Key::ArrowDown);
        h.event(egui::Event::PointerGone);
        h.step();
        assert!(is_open_for(&h.ctx, field_id()));
        assert_eq!(
            suffix_background_fill(&h, arrow),
            Some(h.ctx.global_style().visuals.widgets.hovered.weak_bg_fill)
        );
        assert_eq!(suffix_background_fill(&h, clear), None);
        key(&mut h, Key::Escape);
        assert!(!is_open_for(&h.ctx, field_id()));
        assert_eq!(suffix_background_fill(&h, arrow), None);
    }

    #[test]
    fn history_field_disabled_arrow_has_no_hover_feedback() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(true);
        h.state_mut().options.availability = Err("履歴はありません");
        h.run_steps(3);
        let viewport = h.ctx.viewport_id();
        let arrow = h.ctx.data(|data| {
            data.get_temp::<egui::Rect>(arrow_rect_key(viewport, field_id()))
                .unwrap()
        });
        h.hover_at(arrow.center());
        h.step();
        assert!(h.get_by_label("入力履歴").accesskit_node().is_disabled());
        assert_ne!(
            h.output().platform_output.cursor_icon,
            egui::CursorIcon::PointingHand
        );
        assert_eq!(suffix_background_fill(&h, arrow), None);
    }

    #[test]
    #[expect(
        deprecated,
        reason = "Windows IME still supplies Enabled before Preedit"
    )]
    fn search_clear_disabled_composition_has_no_hover_feedback() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(true);
        h.state_mut().options.clear_input = true;
        h.run_steps(3);
        h.event(egui::Event::Ime(egui::ImeEvent::Enabled));
        h.event(egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "変換".into(),
            active_range_chars: None,
        }));
        h.step();
        let clear = clear_rect_for_test(&h.ctx, field_id()).unwrap();
        h.hover_at(clear.center());
        h.step();
        for lose_focus in [false, true] {
            if lose_focus {
                h.ctx
                    .memory_mut(|memory| memory.surrender_focus(field_id()));
                h.run_steps(2);
            }
            assert!(crate::ime_focus::ime_composition_unfinished(&h.ctx));
            assert!(h.get_by_label("入力を消す").accesskit_node().is_disabled());
            assert_ne!(
                h.output().platform_output.cursor_icon,
                egui::CursorIcon::PointingHand
            );
            assert_eq!(suffix_background_fill(&h, clear), None);
        }
    }

    #[test]
    fn search_clear_suffix_does_not_allocate_an_extra_parent_item_gap() {
        for history in [false, true] {
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(400.0, 100.0))
                .build_ui_state(
                    move |ui, (clear, field, occupied): &mut (bool, egui::Rect, egui::Rect)| {
                        ui.horizontal(|ui| {
                            let output = ui.add_enabled_ui(true, |ui| {
                                show_singleline(
                                    ui,
                                    &mut "下書き".to_owned(),
                                    None,
                                    field_id(),
                                    &[],
                                    HistoryFieldOptions {
                                        visible: history,
                                        clear_input: *clear,
                                        ..Default::default()
                                    },
                                    |edit| edit.desired_width(220.0).hint_text("検索欄"),
                                )
                            });
                            *field = output.inner.text.response.rect;
                            *occupied = output.response.rect;
                            ui.label("後続");
                        });
                    },
                    (false, egui::Rect::NOTHING, egui::Rect::NOTHING),
                );
            h.run();
            let baseline = (h.state().1, h.state().2);
            h.state_mut().0 = true;
            h.run();
            assert_eq!((h.state().1, h.state().2), baseline, "history={history}");
            assert!((h.state().2.right() - h.state().1.right()).abs() <= 0.5);
            assert!(
                h.state()
                    .1
                    .contains_rect(h.get_by_label("入力を消す").rect())
            );
        }
    }

    #[test]
    fn search_clear_suffix_hides_empty_disabled_and_preserves_field_geometry() {
        for history in [false, true] {
            let mut h = harness(true);
            h.state_mut().options.clear_input = true;
            h.state_mut().options.visible = history;
            h.run_steps(3);
            let field = h.state().rect;
            let clear = h.get_by_label("入力を消す").rect();
            assert!(field.contains_rect(clear));
            if history {
                let arrow = h.get_by_label("入力履歴").rect();
                assert!(clear.right() <= arrow.left());
            }
            h.state_mut().text.clear();
            h.run_steps(2);
            assert!(h.query_by_label("入力を消す").is_none());
            assert_eq!(h.state().rect, field);
            h.state_mut().text = "another draft".into();
            h.state_mut().enabled = false;
            h.run_steps(2);
            assert!(h.query_by_label("入力を消す").is_none());
        }
    }

    #[test]
    fn search_clear_press_release_batched_enter_history_and_pending_focus_are_exclusive() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for pending in [false, true] {
            let mut h = harness(!pending);
            h.state_mut().options.clear_input = true;
            h.run_steps(3);
            if pending {
                h.state_mut().options.focus_pending = true;
            } else {
                key(&mut h, Key::ArrowDown);
                assert!(popup(&h).is_some());
            }
            let clear = h.get_by_label("入力を消す").rect().center();
            h.key_press(Key::Enter);
            pointer(&mut h, clear, true);
            assert!(h.state().focused);
            assert_eq!(h.state().text, "draft");
            assert!(popup(&h).is_none());
            assert!(clear_interaction_for(&h.ctx, field_id()));
            h.step();
            assert!(clear_interaction_for(&h.ctx, field_id()));
            assert!(h.state().focused);
            assert_eq!(h.state().text, "draft");
            h.key_press(Key::Enter);
            pointer(&mut h, clear, false);
            // key_press queues Enter press/release in separate frames. Inspect
            // the actual pointer-release pass: by the following key-release
            // frame the empty field has already removed its suffix and its ID.
            assert_eq!(
                h.state().clear_releases,
                [ClearReleaseObservation {
                    enter_before_field: true,
                    owned_before_field: true,
                    field_interacting: true,
                    clear_clicked: true,
                }]
            );
            assert!(h.state().text.is_empty());
            assert_eq!(h.state().cleared, 1);
            assert_eq!(h.state().submitted, 0);
            h.run_steps(2);
            assert!(h.state().text.is_empty());
            assert_eq!(h.state().cleared, 1);
            assert_eq!(h.state().submitted, 0);
            assert_eq!(h.state().departed, 0);
            assert!(h.state().picked.is_empty());
            assert!(h.state().focused);
        }
    }

    #[test]
    fn search_clear_behind_history_row_does_not_capture_its_split_press_release() {
        history_row_over_rear_clear_split_press_release(false);
    }

    #[test]
    fn search_clear_behind_history_delete_does_not_capture_its_split_press_release() {
        history_row_over_rear_clear_split_press_release(true);
    }

    fn history_row_over_rear_clear_split_press_release(delete: bool) {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        struct Overlap {
            front: String,
            rear: String,
            focus_front: bool,
            picked: Vec<usize>,
            deleted: Vec<usize>,
            rear_claimed: bool,
            rear_focus_requested: bool,
            rear_changed: bool,
            rear_focused: bool,
        }
        let front_id = Id::unique("overlapping_history_front");
        let rear_id = Id::unique("overlapping_history_rear");
        let mut h = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ime_focus::install_ime_input_policy(ctx);
                crate::ui_fonts::configure_fonts(ctx);
            })
            .with_size(egui::vec2(400.0, 240.0))
            .build_ui_state(
                move |ui, state: &mut Overlap| {
                    let front = show_singleline(
                        ui,
                        &mut state.front,
                        Some(&mut state.focus_front),
                        front_id,
                        &["履歴から選ぶ".to_owned()],
                        HistoryFieldOptions::default(),
                        |edit| edit.desired_width(280.0).hint_text("前面の入力欄"),
                    );
                    if let HistoryFieldAction::Pick(picked) = front.action {
                        state.picked.push(picked);
                        crate::keyboard_input::claim_text_input_submit(ui.ctx(), front_id);
                    }
                    if let HistoryFieldAction::Delete(deleted) = front.action {
                        state.deleted.push(deleted);
                    }
                    // App's focus/submit routing also asks before drawing this field.
                    state.rear_claimed |= clear_interaction_for(ui.ctx(), rear_id);
                    let rear = show_singleline(
                        ui,
                        &mut state.rear,
                        None,
                        rear_id,
                        &[],
                        HistoryFieldOptions {
                            visible: false,
                            clear_input: true,
                            ..Default::default()
                        },
                        |edit| {
                            edit.desired_width(if delete { 280.0 } else { 240.0 })
                                .hint_text("背面の入力欄")
                        },
                    );
                    state.rear_claimed |= rear.clear_interacting;
                    state.rear_focus_requested |= rear.focus_requested;
                    state.rear_changed |= rear.text.response.changed()
                        || rear.action == HistoryFieldAction::ClearInput;
                    state.rear_focused |= rear.text.response.has_focus();
                },
                Overlap {
                    front: "前面の下書き".into(),
                    rear: "背面の下書き".into(),
                    focus_front: true,
                    picked: Vec::new(),
                    deleted: Vec::new(),
                    rear_claimed: false,
                    rear_focus_requested: false,
                    rear_changed: false,
                    rear_focused: false,
                },
            );
        h.run_steps(3);
        h.key_press(Key::ArrowDown);
        h.run_steps(3);
        let row = h.get_by_label("履歴から選ぶ").rect();
        let delete_rect = delete_rect_for_test(&h.ctx, front_id, 0).unwrap();
        let clear = clear_rect_for_test(&h.ctx, rear_id).unwrap();
        let overlap = row.intersect(clear);
        assert!(
            overlap.is_positive(),
            "history row must cover the rear clear button: {row:?} {clear:?}"
        );
        let pos = overlap.center();
        // With equal field widths this overlap now lands on the new suffix.
        // The shorter rear field keeps the original regression on the body.
        assert_eq!(delete_rect.contains(pos), delete);
        let row_id = h.ctx.viewport(|viewport| {
            viewport
                .prev_pass
                .widgets
                .get_layer(egui::LayerId::new(
                    egui::Order::Foreground,
                    popup_id(front_id),
                ))
                .find(|widget| widget.rect == row && widget.sense.senses_click())
                .unwrap()
                .id
        });
        let target_id = if delete {
            delete_button_id(front_id, 0)
        } else {
            row_id
        };
        assert_eq!(
            h.ctx.layer_id_at(pos),
            Some(egui::LayerId::new(
                egui::Order::Foreground,
                popup_id(front_id)
            ))
        );
        h.event(egui::Event::PointerMoved(pos));
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
        assert!(h.ctx.pointer_button_targets().iter().any(
            |(_, button, pressed, target, allowed)| {
                *button == egui::PointerButton::Primary
                    && *pressed
                    && *target == Some(target_id)
                    && *allowed
            }
        ));
        assert!(is_open_for(&h.ctx, front_id));
        assert!(h.state().picked.is_empty());
        assert!(!h.state().rear_claimed && !h.state().rear_focused);
        h.step(); // Holding the foreground row cannot acquire the rear button.
        assert!(is_open_for(&h.ctx, front_id));
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
        assert!(h.ctx.pointer_button_targets().iter().any(
            |(_, button, pressed, target, allowed)| {
                *button == egui::PointerButton::Primary
                    && !*pressed
                    && *target == Some(target_id)
                    && *allowed
            }
        ));
        assert!(
            h.ctx
                .input(|input| input.pointer.button_edges().any(|edge| {
                    edge.button == egui::PointerButton::Primary
                        && !edge.pressed
                        && edge.click.is_some()
                }))
        );
        h.run_steps(2);
        if delete {
            assert!(h.state().picked.is_empty());
            assert_eq!(h.state().deleted, [0]);
            assert!(is_open_for(&h.ctx, front_id));
        } else {
            assert_eq!(h.state().picked, [0]);
            assert!(h.state().deleted.is_empty());
            assert!(!is_open_for(&h.ctx, front_id));
        }
        assert_eq!(h.state().front, "前面の下書き");
        assert_eq!(h.state().rear, "背面の下書き");
        assert!(!h.state().rear_claimed);
        assert!(!h.state().rear_focus_requested);
        assert!(!h.state().rear_changed);
        assert!(!h.state().rear_focused);
    }

    #[test]
    #[expect(
        deprecated,
        reason = "Windows IME still supplies Enabled before Preedit"
    )]
    fn search_clear_disabled_for_viewport_composition_and_unfinished_focus_loss() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(true);
        h.state_mut().options.clear_input = true;
        h.run_steps(3);
        h.event(egui::Event::Ime(egui::ImeEvent::Enabled));
        h.event(egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "変換".into(),
            active_range_chars: None,
        }));
        h.step();
        assert!(h.get_by_label("入力を消す").accesskit_node().is_disabled());
        let before = h.state().text.clone();
        let clear = h.get_by_label("入力を消す").rect().center();
        pointer(&mut h, clear, true);
        pointer(&mut h, clear, false);
        assert_eq!(h.state().text, before);
        assert_eq!(h.state().cleared, 0);
        h.ctx
            .memory_mut(|memory| memory.surrender_focus(field_id()));
        h.run_steps(2);
        assert!(crate::ime_focus::ime_composition_unfinished(&h.ctx));
        assert!(h.get_by_label("入力を消す").accesskit_node().is_disabled());
        h.event(egui::Event::Ime(egui::ImeEvent::Disabled));
        h.run_steps(2);
        assert!(!h.get_by_label("入力を消す").accesskit_node().is_disabled());
    }

    #[test]
    fn search_clear_disabled_while_another_field_owns_viewport_composition() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let other_id = Id::unique("other_composing_field");
        let mut h = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ime_focus::install_ime_input_policy(ctx);
                crate::ui_fonts::configure_fonts(ctx);
            })
            .build_ui_state(
                move |ui, (other, draft, focus): &mut (String, String, bool)| {
                    show_singleline(
                        ui,
                        other,
                        Some(focus),
                        other_id,
                        &[],
                        HistoryFieldOptions {
                            visible: false,
                            ..Default::default()
                        },
                        |edit| edit.id(other_id).hint_text("別の入力欄"),
                    );
                    show_singleline(
                        ui,
                        draft,
                        None,
                        field_id(),
                        &[],
                        HistoryFieldOptions {
                            visible: false,
                            clear_input: true,
                            ..Default::default()
                        },
                        |edit| edit.desired_width(280.0).hint_text("検索の入力欄"),
                    );
                },
                (String::new(), "keep draft".into(), true),
            );
        h.run_steps(3);
        h.event(egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "変換".into(),
            active_range_chars: None,
        }));
        h.step();
        assert!(h.ctx.memory(|memory| memory.has_focus(other_id)));
        assert!(h.get_by_label("入力を消す").accesskit_node().is_disabled());
        assert_eq!(h.state().1, "keep draft");
    }

    #[test]
    fn history_field_arrows_pick_and_plain_enter_are_exclusive() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(true);
        h.run_steps(3);
        key(&mut h, Key::ArrowUp);
        assert!(popup(&h).is_none());
        key(&mut h, Key::ArrowDown);
        assert_eq!(popup(&h).unwrap().highlight, Some(0));
        key(&mut h, Key::ArrowDown);
        assert_eq!(popup(&h).unwrap().highlight, Some(1));
        key(&mut h, Key::ArrowUp);
        assert_eq!(popup(&h).unwrap().highlight, Some(0));
        key(&mut h, Key::Enter);
        assert_eq!(h.state().picked, [0]);
        assert_eq!(h.state().submitted, 0);
        assert!(popup(&h).is_none());
        assert!(!h.state().focused);
        h.state_mut().request_focus = true;
        h.run_steps(3);
        h.get_by_label("入力履歴").click();
        h.run_steps(3);
        assert_eq!(popup(&h).unwrap().highlight, None);
        key(&mut h, Key::Enter);
        assert_eq!(h.state().submitted, 1);
        assert_eq!(h.state().picked, [0]);
    }

    #[test]
    fn history_field_escape_closes_only_history_and_restores_plain_escape() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(true);
        h.run_steps(3);
        key(&mut h, Key::ArrowDown);
        key(&mut h, Key::Escape);
        assert!(popup(&h).is_none());
        assert!(h.state().focused);
        assert_eq!(h.state().history_escapes, 1);
        assert_eq!(h.state().escapes, 0);
        key(&mut h, Key::Escape);
        assert_eq!(h.state().escapes, 1);
    }

    #[test]
    fn history_field_ime_does_not_navigate_pick_or_dismiss() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for initially_open in [false, true] {
            let mut h = harness(true);
            h.run_steps(3);
            if initially_open {
                key(&mut h, Key::ArrowDown);
            }
            h.input_mut()
                .events
                .extend([egui::Event::Ime(egui::ImeEvent::Preedit {
                    text: "あ".into(),
                    active_range_chars: None,
                })]);
            h.step();
            for key_to_press in [Key::ArrowDown, Key::ArrowUp, Key::Enter, Key::Escape] {
                key(&mut h, key_to_press);
                assert_eq!(popup(&h).is_some(), initially_open);
                assert!(h.state().picked.is_empty());
                assert_eq!(h.state().submitted, 0);
                assert_eq!(h.state().history_escapes, 0);
            }
        }
    }

    #[test]
    fn history_field_suffix_focus_and_press_release_inside_list() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for initially_focused in [false, true] {
            let mut h = harness(initially_focused);
            h.run_steps(3);
            let rect_key = arrow_rect_key(h.ctx.viewport_id(), field_id());
            let arrow = h
                .ctx
                .data(|data| data.get_temp::<egui::Rect>(rect_key))
                .unwrap()
                .center();
            pointer(&mut h, arrow, true);
            pointer(&mut h, arrow, false);
            h.run_steps(3);
            assert!(popup(&h).is_some());
            assert!(h.state().focused);
            h.state_mut().popup_click_focus.clear();
            pointer(&mut h, arrow, true);
            pointer(&mut h, arrow, false);
            h.run_steps(3);
            assert!(popup(&h).is_none());
            assert!(h.state().focused);
            key(&mut h, Key::ArrowDown);
            let item = h.get_by_label("second").rect().center();
            pointer(&mut h, item, true);
            assert!(h.state().focused);
            assert!(popup(&h).is_some());
            pointer(&mut h, item, false);
            h.run_steps(2);
            assert_eq!(h.state().picked, [1]);
            assert!(h.state().popup_click_focus.iter().all(|focused| *focused));
        }
    }

    #[test]
    fn history_field_edit_outside_disabled_and_hidden_close() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(true);
        h.run_steps(3);
        key(&mut h, Key::ArrowDown);
        h.event(egui::Event::Text("x".into()));
        h.step();
        assert!(popup(&h).is_none());
        key(&mut h, Key::ArrowDown);
        h.get_by_label("Outside").click();
        h.run_steps(3);
        assert!(popup(&h).is_none());
        h.state_mut().request_focus = true;
        h.run_steps(3);
        h.state_mut().enabled = false;
        key(&mut h, Key::ArrowDown);
        assert!(popup(&h).is_none());
        h.state_mut().enabled = true;
        h.state_mut().request_focus = true;
        h.run_steps(3);
        key(&mut h, Key::ArrowDown);
        assert!(popup(&h).is_some());
        h.state_mut().options.visible = false;
        h.run_steps(2);
        assert!(popup(&h).is_none());
        assert!(h.query_by_label("入力履歴").is_none());
    }

    #[test]
    fn history_field_retirement_modal_and_other_popup_preserve_foreground_escape() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for boundary in 0..3 {
            let mut h = harness(true);
            h.run_steps(3);
            key(&mut h, Key::ArrowDown);
            match boundary {
                0 => {
                    h.state_mut().show = false;
                    h.run_steps(2);
                }
                1 => {
                    h.state_mut().modal = true;
                }
                _ => egui::Popup::open_id(&h.ctx, Id::unique("other_popup")),
            }
            key(&mut h, Key::Escape);
            assert!(popup(&h).is_none());
            assert_eq!(h.state().history_escapes, 0);
            assert_eq!(h.state().escapes, 1);
        }
    }

    #[test]
    fn history_field_other_popup_prevents_same_pass_down_reopening() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(true);
        h.run_steps(3);
        key(&mut h, Key::ArrowDown);
        assert!(h.state().focused);
        egui::Popup::open_id(&h.ctx, Id::unique("editing_menu"));
        h.key_down(Key::ArrowDown);
        h.step();
        assert!(popup(&h).is_none());
        assert!(h.state().picked.is_empty());
    }

    #[test]
    fn history_field_wheel_is_consumed_even_outside_popup() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(true);
        h.run_steps(3);
        key(&mut h, Key::ArrowDown);
        h.input_mut().events.extend([
            egui::Event::PointerMoved(egui::pos2(580.0, 300.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -24.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            },
        ]);
        h.step();
        assert!(!h.state().wheel_after);
    }

    #[test]
    fn history_field_empty_and_changing_entries_clamp_highlight() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(true);
        h.run_steps(3);
        for _ in 0..4 {
            key(&mut h, Key::ArrowDown);
        }
        assert_eq!(popup(&h).unwrap().highlight, Some(2));
        h.state_mut().entries.truncate(1);
        h.run_steps(2);
        assert_eq!(popup(&h).unwrap().highlight, Some(0));
        h.state_mut().entries.clear();
        h.run_steps(2);
        assert_eq!(popup(&h).unwrap().highlight, None);
        assert!(h.query_by_label("履歴はありません").is_some());
        key(&mut h, Key::Enter);
        assert!(h.state().picked.is_empty());
        assert_eq!(h.state().submitted, 1);
        assert!(popup(&h).is_none());
    }

    #[test]
    fn history_field_blank_margin_and_scrollbar_do_not_depart() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(true);
        h.run_steps(3);
        h.state_mut().entries = (0..40).map(|i| format!("entry {i}")).collect();
        key(&mut h, Key::ArrowDown);
        let margin = h.state().rect.left_bottom() + egui::vec2(2.0, 2.0);
        for pressed in [true, false] {
            pointer(&mut h, margin, pressed);
            assert!(h.state().focused);
            assert!(popup(&h).is_some());
        }
        let scrollbar = h
            .get_by_role(egui::accesskit::Role::ScrollBar)
            .rect()
            .center();
        for pressed in [true, false] {
            pointer(&mut h, scrollbar, pressed);
            assert!(h.state().focused);
            assert!(popup(&h).is_some());
        }
        assert!(h.state().picked.is_empty());
        assert!(h.state().popup_click_focus.iter().all(|focused| *focused));
    }

    #[test]
    fn history_field_suffix_unavailable_and_focus_loss_retire() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(true);
        h.run_steps(3);
        h.state_mut().options.availability = Err("検索中は使えません");
        key(&mut h, Key::ArrowDown);
        assert!(popup(&h).is_none());
        assert!(h.query_by_label("入力履歴").is_some());
        h.state_mut().options.availability = Ok(());
        h.run_steps(2);
        key(&mut h, Key::ArrowDown);
        assert!(popup(&h).is_some());
        h.input_mut().focused = false;
        h.event(egui::Event::WindowFocused(false));
        h.step();
        assert!(popup(&h).is_none());
    }

    #[test]
    fn history_field_same_input_discard_does_not_pick_twice() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(true);
        h.run_steps(3);
        key(&mut h, Key::ArrowDown);
        h.state_mut().discard_pick = true;
        key(&mut h, Key::Enter);
        assert_eq!(h.state().picked, [0]);
        assert_eq!(h.state().submitted, 0);
    }

    #[test]
    fn history_field_reserved_width_preserves_actual_text_body_for_atom_gaps() {
        for gap in [0.0f32, 4.0, 9.0] {
            let mut h = crate::test_ui::builder()
                .with_context_setup(|ctx| {
                    crate::ime_focus::install_ime_input_policy(ctx);
                    crate::ui_fonts::configure_fonts(ctx);
                })
                .with_size(egui::vec2(600.0, 160.0))
                .build_ui(move |ui| {
                    ui.spacing_mut().icon_spacing = gap;
                    let mut baseline_text = "draft".to_owned();
                    let baseline = show_singleline(
                        ui,
                        &mut baseline_text,
                        None,
                        Id::unique(("history_width_baseline", gap.to_bits())),
                        &[],
                        HistoryFieldOptions { visible: false, ..Default::default() },
                        |edit| edit.desired_width(168.0).clip_text(true).hint_text("Baseline"),
                    );
                    let extra = reserved_width(ui);
                    let mut history_text = "draft".to_owned();
                    let history = show_singleline(
                        ui,
                        &mut history_text,
                        None,
                        Id::unique(("history_width_suffix", gap.to_bits())),
                        &[],
                        HistoryFieldOptions::default(),
                        |edit| edit.desired_width(168.0 + extra).clip_text(true).hint_text("History"),
                    );
                    // Preserve the released whole-editor reservation. The actual
                    // text padding belongs to egui's TextEdit style, not a fixed
                    // 4pt margin inferred from the old toolbar measurement.
                    assert!((baseline.text.response.rect.width() - 168.0).abs() < 0.01);
                    assert!(baseline.text.text_clip_rect.width() > 0.0);
                    assert!(
                        (history.text.text_clip_rect.width() - baseline.text.text_clip_rect.width()).abs() < 0.01,
                        "suffix must preserve the actual text body with gap {gap}: baseline={:?}, history={:?}",
                        baseline.text.text_clip_rect, history.text.text_clip_rect,
                    );
                    assert!(
                        (history.text.response.rect.width() - baseline.text.response.rect.width() - extra).abs() < 0.01,
                        "the outer field must grow by the atom and its gap",
                    );
                });
            h.run_steps(3);
        }
    }

    #[test]
    fn history_field_surrender_focus_is_restored_when_configure_panics() {
        let ctx = Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let draw = |ui: &mut egui::Ui| {
            let mut text = String::new();
            show_singleline(
                ui,
                &mut text,
                None,
                field_id(),
                &[],
                Default::default(),
                |edit| edit.desired_width(280.0).hint_text("Search"),
            );
        };
        ctx.run_ui(Default::default(), draw)
            .drop_without_applying_deltas();
        let rect = arrow_rect_for_test(&ctx, field_id());
        for previous in [
            egui::SurrenderFocusOn::Clicks,
            egui::SurrenderFocusOn::Never,
        ] {
            ctx.options_mut(|options| options.input_options.surrender_focus_on = previous);
            ctx.run_ui(
                egui::RawInput {
                    events: vec![egui::Event::PointerMoved(rect.center())],
                    ..Default::default()
                },
                |ui| {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let mut text = String::new();
                        show_singleline(
                            ui,
                            &mut text,
                            None,
                            field_id(),
                            &[],
                            Default::default(),
                            |_| {
                                assert_eq!(
                                    ctx.options(|options| options.input_options.surrender_focus_on),
                                    egui::SurrenderFocusOn::Never
                                );
                                panic!("exercise configure unwinding");
                            },
                        );
                    }));
                    assert!(result.is_err());
                    assert_eq!(
                        ctx.options(|options| options.input_options.surrender_focus_on),
                        previous
                    );
                },
            )
            .drop_without_applying_deltas();
        }
    }

    #[test]
    fn click_then_type_history_reserved_focus_same_pass_unchanged() {
        // out of scope: pinned to the pre-change result
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = harness(false);
        h.state_mut().text.clear();
        h.run_steps(3);
        assert!(!h.ctx.memory(|m| m.has_focus(field_id())));
        let p = h.state().rect.center();
        h.event(egui::Event::PointerMoved(p));
        h.step();
        assert!(!h.ctx.memory(|m| m.had_focus_last_frame(field_id())));
        h.state_mut().options.focus_pending = true;
        h.input_mut().events.extend([
            egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::Text("t".into()),
        ]);
        h.step();
        assert!(h.state().focused);
        assert_eq!(h.state().text, "t");
        let range = egui::TextEdit::load_state(&h.ctx, field_id())
            .unwrap()
            .cursor
            .char_range()
            .unwrap();
        // Old events inserts t first; the same-pass press then maps to 0 in the empty hint galley.
        assert_eq!((range.primary.index.0, range.secondary.index.0), (0, 0));
        h.state_mut().options.focus_pending = false;
        h.event(egui::Event::Text("ag".into()));
        h.step();
        assert_eq!(h.state().text, "agt");
        let range = egui::TextEdit::load_state(&h.ctx, field_id())
            .unwrap()
            .cursor
            .char_range()
            .unwrap();
        assert_eq!((range.primary.index.0, range.secondary.index.0), (2, 2));
    }

    #[test]
    fn history_field_pending_focus_is_not_granted_after_retirement() {
        for cause in ["disabled", "hidden", "unavailable"] {
            let ctx = Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            ctx.run_ui(Default::default(), |ui| {
                store(
                    &ctx,
                    HistoryPopupState {
                        owner: field_id(),
                        highlight: None,
                        drawn_pass: ctx.cumulative_pass_nr(),
                    },
                );
                if cause == "disabled" {
                    ui.disable();
                }
                let mut text = String::new();
                show_singleline(
                    ui,
                    &mut text,
                    None,
                    field_id(),
                    &[],
                    HistoryFieldOptions {
                        visible: cause != "hidden",
                        availability: if cause == "unavailable" {
                            Err("unavailable")
                        } else {
                            Ok(())
                        },
                        focus_pending: true,
                        ..Default::default()
                    },
                    |edit| edit.hint_text("Search"),
                );
                assert!(state(&ctx).is_none());
                assert!(
                    !ctx.memory(|m| m.has_focus(field_id())),
                    "retired reservation: {cause}"
                );
            })
            .drop_without_applying_deltas();
        }
    }

    #[test]
    fn history_field_text_or_paste_with_enter_submits_edit_instead_of_history() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for edit in [
            egui::Event::Text("x".into()),
            egui::Event::Paste("x".into()),
        ] {
            let mut h = harness(true);
            h.run_steps(3);
            key(&mut h, Key::ArrowDown);
            h.input_mut().events.extend([
                edit,
                egui::Event::Key {
                    key: Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            h.step();
            assert_eq!(h.state().text, "draftx");
            assert_eq!(h.state().submitted, 1);
            assert!(h.state().picked.is_empty());
            assert!(popup(&h).is_none());
        }
    }

    #[test]
    fn history_field_popup_and_close_are_viewport_owned_even_with_same_widget_id() {
        let ctx = Context::default();
        crate::ime_focus::install_ime_input_policy(&ctx);
        crate::ui_fonts::configure_fonts(&ctx);
        let sibling = egui::ViewportId::from_hash_of("history_field_viewport");
        let input = |viewport_id| {
            let mut input = egui::RawInput {
                viewport_id,
                ..Default::default()
            };
            input.viewports.insert(
                sibling,
                egui::ViewportInfo {
                    parent: Some(egui::ViewportId::ROOT),
                    ..Default::default()
                },
            );
            input
        };
        let mut root_arrow_rect = None;
        for viewport in [egui::ViewportId::ROOT, sibling] {
            ctx.run_ui(input(viewport), |ui| {
                let mut focus = true;
                let mut text = String::new();
                store(
                    &ctx,
                    HistoryPopupState {
                        owner: field_id(),
                        highlight: Some(0),
                        drawn_pass: ctx.cumulative_pass_nr(),
                    },
                );
                show_singleline(
                    ui,
                    &mut text,
                    Some(&mut focus),
                    field_id(),
                    &["entry".into()],
                    HistoryFieldOptions::default(),
                    |edit| {
                        edit.desired_width(if viewport == egui::ViewportId::ROOT {
                            180.0
                        } else {
                            280.0
                        })
                    },
                );
                assert!(state(&ctx).is_some());
                let rect_key = arrow_rect_key(viewport, field_id());
                let rect = ctx
                    .data(|data| data.get_temp::<egui::Rect>(rect_key))
                    .unwrap();
                if viewport == egui::ViewportId::ROOT {
                    root_arrow_rect = Some(rect);
                } else {
                    assert_ne!(Some(rect), root_arrow_rect);
                    let root_key = arrow_rect_key(egui::ViewportId::ROOT, field_id());
                    assert_eq!(
                        ctx.data(|data| data.get_temp::<egui::Rect>(root_key)),
                        root_arrow_rect
                    );
                }
            })
            .drop_without_applying_deltas();
        }
        ctx.run_ui(input(sibling), |_ui| {
            close(&ctx);
            assert!(state(&ctx).is_none());
        })
        .drop_without_applying_deltas();
        ctx.run_ui(input(egui::ViewportId::ROOT), |_ui| {
            assert_eq!(state(&ctx).unwrap().owner, field_id());

            let rect_key = arrow_rect_key(egui::ViewportId::ROOT, field_id());
            assert_eq!(
                ctx.data(|data| data.get_temp::<egui::Rect>(rect_key)),
                root_arrow_rect
            );
        })
        .drop_without_applying_deltas();
    }

    #[test]
    #[cfg(windows)]
    fn history_field_native_arrows_enter_numpad_enter_and_escape_stay_in_viewport() {
        let _input = crate::key_input::lock_test_input();
        for (key_to_press, virtual_key, extended) in [
            (Key::ArrowDown, 0x28, false),
            (Key::ArrowUp, 0x26, false),
            (Key::Enter, 0x0D, false),
            (Key::Enter, 0x0D, true),
            (Key::Escape, 0x1B, false),
        ] {
            let mut h = harness(true);
            h.run_steps(3);
            if key_to_press != Key::ArrowDown {
                key(&mut h, Key::ArrowDown);
            }
            let sibling = egui::ViewportId::from_hash_of("history_sibling");
            let edge = |source_viewport| crate::key_input::KeyEdge {
                operation_id: crate::key_input::KeyOperationId::unassigned(),
                source_hwnd: 0,
                source_viewport,
                virtual_key,
                scan_code: 0,
                extended,
                pressed: true,
                repeat: false,
                ctrl: false,
                shift: false,
                alt: false,
            };
            crate::key_input::set_test_routed_frame(vec![
                edge(egui::ViewportId::ROOT),
                edge(sibling),
            ]);
            key(&mut h, key_to_press);
            assert!(!crate::key_input::pressed_key_down(
                egui::ViewportId::ROOT,
                |edge| edge.virtual_key == virtual_key
            ));
            assert!(crate::key_input::pressed_key_down(sibling, |edge| edge
                .virtual_key
                == virtual_key));
            if key_to_press == Key::Enter {
                assert_eq!(h.state().picked, [0]);
            }
            crate::key_input::clear_test_frame();
        }
    }
}
