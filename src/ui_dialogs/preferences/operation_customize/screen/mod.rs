//! Operation customization screen and its single small-window owner.
use super::{change, controls, model, row_owner};
use crate::{
    assigned_route as route,
    keymap::{Chord, KeyAction, Keymap, OperationScreenId as Screen},
    operation_customize_share::OperationCustomizeBundle,
    ring_shortcut::*,
    settings::Settings,
};
use controls::OperationOverviewTarget as Target;
use eframe::egui;
mod action_pick;
pub(super) mod assignment;
mod detail;
mod gesture;
mod input;
mod input_add;
mod input_windows;
mod key_pick;
mod key_press;
mod settings_page;
mod state;
mod table;
mod windows;
pub(crate) use state::*;
const OPEN: &[Screen] = route::NEW_ASSIGNMENT_SCREENS;
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Outcome {
    None,
    Save,
    Discard,
    Share,
}
pub(crate) fn show(
    ctx: &egui::Context,
    settings: &mut Settings,
    state: &mut State,
    keys_allowed: bool,
) -> Outcome {
    cache(settings, state);
    let blocked = !matches!(state.small, SmallWindow::None);
    let mut result = Outcome::None;
    // Snapshot the owner before drawing. Newly opened windows cannot consume the
    // key that activated their parent, and a closing frame remains disabled.
    if let SmallWindow::KeyPick(k) = &mut state.small {
        if k.purpose == KeyPurpose::Assign {
            key_preview(settings, k);
        }
    }
    let accept_before = windows::can_accept(&state.small, settings);
    let mut command = if keys_allowed {
        windows::keyboard(ctx, &mut state.small)
    } else {
        windows::Command::TextInput
    };
    if !accept_before && matches!(command, windows::Command::Accept) {
        command = windows::Command::None;
    }
    let rect = ctx.content_rect();
    egui::Area::new(egui::Id::unique("operation_screen"))
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .movable(false)
        .show(ctx, |ui| {
            ui.spacing_mut().scroll = super::operation_scroll_style();
            ui.set_min_size(rect.size());
            ui.set_max_size(rect.size());
            ui.painter()
                .rect_filled(rect, 0.0, ui.visuals().window_fill());
            if blocked {
                ui.disable();
            }
            let inner = rect.shrink(12.0);
            let mut content = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(inner)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            let ui = &mut content;
            let header_height = ui
                .text_style_height(&egui::TextStyle::Heading)
                .max(ui.spacing().interact_size.y + 4.0);
            let (_, header_rect) = ui.allocate_space(egui::vec2(inner.width(), header_height));
            if !matches!(state.small, SmallWindow::None) {
                ui.disable();
            }
            ui.separator();
            let available = ui.available_rect_before_wrap();
            if state.tab == Tab::Settings {
                let mut body = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(available)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                if settings_page::draw(&mut body, settings, state) {
                    result = Outcome::Share;
                }
            } else {
                let right_width = if state.tab == Tab::Operations {
                    (available.width() * 0.36).clamp(380.0, 500.0).floor()
                } else {
                    available.width()
                        - (available.width() - 730.0 - 64.0)
                            .clamp(260.0, 380.0)
                            .floor()
                        - 24.0
                };
                let split = available.right() - right_width - 12.0;
                let left_rect = egui::Rect::from_min_max(
                    available.min,
                    egui::pos2(split - 12.0, available.bottom()),
                );
                let right_rect = egui::Rect::from_min_max(
                    egui::pos2(split + 12.0, available.top()),
                    available.max,
                );
                ui.painter().line_segment(
                    [
                        egui::pos2(split, available.top()),
                        egui::pos2(split, available.bottom()),
                    ],
                    ui.visuals().widgets.noninteractive.bg_stroke,
                );
                let mut left = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(left_rect)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                if state.tab == Tab::Operations {
                    table::draw(&mut left, settings, state);
                } else {
                    input::selector(&mut left, settings, state);
                }
                let mut right = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(right_rect)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                if state.tab == Tab::Operations {
                    detail::draw(&mut right, settings, state);
                } else {
                    input::detail(&mut right, settings, state);
                }
            }
            let mut band = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(header_rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            if blocked || !matches!(state.small, SmallWindow::None) {
                band.disable();
            }
            let ui = &mut band;
            ui.horizontal(|ui| {
                ui.heading("操作カスタマイズ");
                let previous = state.tab;
                if ui
                    .add(egui::Button::new("操作から探す").selected(state.tab == Tab::Operations))
                    .clicked()
                {
                    state.tab = Tab::Operations;
                }
                if ui
                    .add(egui::Button::new("入力から決める").selected(state.tab == Tab::Input))
                    .clicked()
                {
                    state.tab = Tab::Input;
                }
                if previous != state.tab {
                    state.reveal = if state.tab == Tab::Input {
                        Some(Reveal::Input(state.input.clone()))
                    } else {
                        state.selected.clone().map(Reveal::Operation)
                    };
                }
                if ui
                    .add(egui::Button::new("動きの設定").selected(state.tab == Tab::Settings))
                    .clicked()
                {
                    state.tab = Tab::Settings;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if windows::activated(&ui.button("保存して閉じる"), command) {
                        result = Outcome::Save;
                    }
                    if windows::activated(&ui.button("変更を捨てて閉じる"), command) {
                        result = request_close(settings, state);
                    }
                });
            });
        });
    if !blocked && !matches!(state.small, SmallWindow::None) {
        ctx.request_discard("operation screen opened modal");
    }
    if !matches!(state.small, SmallWindow::None) {
        result = Outcome::None;
    }
    cache(settings, state);
    if let Some(outcome) = windows::show(ctx, settings, state, command) {
        result = outcome;
    }
    result
}
// External close requests replace any unfinished child draft. No child has
// written settings until its own decision, so discarding it loses no assignment.
pub(crate) fn request_close(settings: &Settings, state: &mut State) -> Outcome {
    if state.dirty(settings) {
        state.small = SmallWindow::Confirm(Confirm::Discard);
        Outcome::None
    } else {
        Outcome::Discard
    }
}
pub(crate) fn label(t: &Target) -> String {
    match t {
        Target::Key(k) => row_owner::key_label(*k).into(),
        Target::Ring { action, .. } => row_owner::label(action, screen_of(t)),
    }
}
pub(crate) fn apply(settings: &mut Settings, state: &mut State, request: &change::Request) {
    if let Ok(result) = change::calculate(&settings.ring_shortcuts, request, OPEN) {
        settings.ring_shortcuts = result.settings;
        state.changed();
    }
}
// Measure the same Button font, padding, and interactive minimum as the widget.
fn button_size(ui: &egui::Ui, text: &str) -> egui::Vec2 {
    let text = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Button,
    );
    (text.size() + 2.0 * ui.spacing().button_padding)
        .max(ui.spacing().interact_size)
        .ceil()
}
// Reserve a column without centering its contents. Measure this pass's text,
// then paint the same galley in a top-down child at the reserved left edge.
fn wrapped_label(
    ui: &mut egui::Ui,
    width: f32,
    text: impl Into<egui::WidgetText>,
) -> egui::Response {
    let galley = text.into().into_galley(
        ui,
        Some(egui::TextWrapMode::Wrap),
        width,
        egui::TextStyle::Body,
    );
    let (_, rect) = ui.allocate_space(egui::vec2(width, galley.size().y.ceil()));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.add(egui::Label::new(galley))
}
fn open_action(state: &mut State, action: KeyAction) {
    state.tab = Tab::Operations;
    state.filters = Filters::default();
    state.selected = Some(Target::Key(action));
    state.reveal = state.selected.clone().map(Reveal::Operation);
}
#[doc(hidden)]
pub mod snapshots;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use tests::{
    assert_dialog_ownership, stage3_contract, typing_fields, typing_input_fields,
};

pub(super) fn scroll<R>(
    ui: &mut egui::Ui,
    id: &str,
    height: f32,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::scroll_area::ScrollAreaOutput<R> {
    let width = super::scroll_content_width(ui);
    egui::ScrollArea::vertical()
        .id_salt(id)
        .max_height(height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.set_max_width(width);
            super::align_wrapping_content(ui);
            let rect = ui.available_rect_before_wrap();
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            let result = contents(&mut child);
            ui.advance_cursor_after_rect(child.min_rect());
            result
        })
}

#[cfg(test)]
pub(crate) fn layout_contract() {
    tests::operation_screen_layout_rows_sections_and_filters_are_visible_at_all_sizes();
}
