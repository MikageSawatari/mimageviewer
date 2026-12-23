//! Operation customization: one draft, two assignment views and behavior settings.
use super::*;
use crate::assigned_route as route;
use crate::keymap::{KeyAction, OperationScreenId as Screen};
mod behavior;
mod by_input;
pub(in crate::ui_dialogs::preferences) mod by_operation;
mod candidates;
pub(crate) mod controls;
pub mod model;
pub(crate) mod snapshots;
#[cfg(test)]
mod tests;
use model::Input;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OperationCustomizeTab {
    Commands,
    Input,
    Settings,
}
impl OperationCustomizeTab {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Commands => "操作から探す",
            Self::Input => "入力から決める",
            Self::Settings => "動きの設定",
        }
    }
}
#[derive(Default)]
pub(crate) struct View {
    pub input: Input,
    pub filter_screen: Option<Screen>,
    pub input_screen: Option<Screen>,
    pub key_input: String,
    pub key_editor_open: bool,
    pub reset_confirm: bool,
    pub reveal_confirmation: bool,
    pub category: String,
    pub candidate_search: String,
    pub candidate_category: String,
    pub selected: Option<controls::OperationOverviewTarget>,
    pub targets: Vec<Screen>,
    pub pending: Option<model::Proposal>,
    pub input_filter: usize,
    pub rows: Option<by_operation::Rows>,
    pub candidates: Option<candidates::Cache>,
    pub share_requested: bool,
    pub expanded_screens: bool,
    pub expanded_gestures: bool,
}
pub(crate) fn tabs(ui: &mut egui::Ui, state: &mut PreferencesState) {
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.horizontal(|ui| {
            let width = (ui.available_width() - ui.spacing().item_spacing.x * 2.0) / 3.0;
            for tab in [
                OperationCustomizeTab::Commands,
                OperationCustomizeTab::Input,
                OperationCustomizeTab::Settings,
            ] {
                let selected = state.operation_tab == tab;
                let text = if selected {
                    egui::RichText::new(tab.label()).strong()
                } else {
                    egui::RichText::new(tab.label())
                };
                if ui
                    .add_sized([width, 28.0], egui::Button::new(text).selected(selected))
                    .clicked()
                {
                    change_tab(state, tab);
                }
            }
        });
    });
}
pub(crate) fn draw(ui: &mut egui::Ui, state: &mut PreferencesState, blocked: bool) {
    match state.operation_tab {
        OperationCustomizeTab::Commands => by_operation::draw(ui, state, blocked),
        OperationCustomizeTab::Input => by_input::draw(ui, state, blocked),
        OperationCustomizeTab::Settings => {
            egui::ScrollArea::vertical()
                .id_salt("operation_behavior")
                .show(ui, |ui| behavior::draw(ui, state));
        }
    }
}

pub(crate) fn confirmation(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let Some(p) = state.operation_view.pending.clone() else {
        return;
    };
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.strong(if p.grouped {
            "変わる画面"
        } else {
            "割り当てを入れ替えますか"
        });
        // Keep the decision controls before a potentially long preview, including at 200%.
        let buttons = ui.horizontal(|ui| {
            if ui
                .button(if p.grouped {
                    "変更する"
                } else {
                    "入れ替える"
                })
                .clicked()
            {
                if let Some(p) = state.operation_view.pending.take() {
                    p.apply(&mut state.settings.ring_shortcuts);
                }
            }
            if ui.button("やめる").clicked() {
                state.operation_view.pending = None;
            }
        });
        if std::mem::take(&mut state.operation_view.reveal_confirmation) {
            buttons.response.scroll_to_me(Some(egui::Align::BOTTOM));
        }
        egui::CollapsingHeader::new("変更の内容")
            .default_open(true)
            .show(ui, |ui| {
                for c in &p.changes {
                    ui.label(format!(
                        "{} / {} → {}",
                        c.screen.label(),
                        c.before.label_for_context(route::legacy_context(c.screen)),
                        c.after.label_for_context(route::legacy_context(c.screen))
                    ));
                }
                for (s, reason) in &p.unchanged {
                    ui.label(format!(
                        "変わらない画面: {} / {}。今の割り当てを残します",
                        s.label(),
                        reason
                    ));
                }
                if !p.inherited.is_empty() {
                    ui.label(format!(
                        "画像を引き継いでいる画面 (そこも変わります): {}",
                        p.inherited
                            .iter()
                            .map(|s| s.label())
                            .collect::<Vec<_>>()
                            .join("、")
                    ));
                }
            });
    });
}
fn propose(
    state: &mut PreferencesState,
    input: Input,
    action: RingActionId,
    targets: &[Screen],
    grouped: bool,
) {
    let p = model::Proposal::new(
        &state.settings.ring_shortcuts,
        input,
        action,
        targets,
        state.assignment_screens,
        grouped,
    );
    if p.needs_confirmation() {
        state.operation_view.pending = Some(p);
        state.operation_view.reveal_confirmation = true;
    } else {
        p.apply(&mut state.settings.ring_shortcuts);
    }
}
fn access(response: &egui::Response, label: impl Into<String>) {
    let label = label.into();
    crate::ui_helpers::set_accessibility_label_with(response, || label);
}

#[derive(Clone, Debug)]
pub(crate) enum GestureDestination {
    Legacy(RightDragContext),
    Screen(Screen),
    Assign(Vec<Screen>),
}
impl OperationMouseGestureRecorder {
    pub(crate) fn context(&self) -> RightDragContext {
        match &self.destination {
            GestureDestination::Legacy(c) => *c,
            GestureDestination::Screen(s) => {
                controls::right_drag_context_for_ring_context(route::legacy_context(*s))
            }
            GestureDestination::Assign(s) => controls::right_drag_context_for_ring_context(
                route::legacy_context(s.first().copied().unwrap_or(Screen::Image)),
            ),
        }
    }
    pub(crate) fn destination_label(&self) -> &'static str {
        match &self.destination {
            GestureDestination::Legacy(c) => c.label(),
            GestureDestination::Screen(s) => s.label(),
            GestureDestination::Assign(_) => "選んだ画面",
        }
    }
}

pub(crate) fn change_tab(state: &mut PreferencesState, tab: OperationCustomizeTab) {
    if state.operation_tab == tab {
        return;
    }
    state.command_capture_slot = None;
    state.command_edit_loaded_for = None;
    state.command_editor_source_chord = None;
    state.operation_assignment_editor = None;
    state.operation_mouse_gesture_recorder = None;
    state.operation_view.pending = None;
    state.operation_view.reset_confirm = false;
    state.operation_tab = tab;
}

/// One hit target and one selection background for all cells of a row.
fn table_row(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    name: &str,
    selected: bool,
    stripe: bool,
    cells: &[(&str, f32)],
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::accesskit::Role::Button,
            ui.is_enabled(),
            selected,
            name,
        )
    });
    access(&response, name);
    let fill = if selected {
        ui.visuals().selection.bg_fill
    } else if response.hovered() {
        ui.visuals().widgets.hovered.bg_fill
    } else if stripe {
        ui.visuals().faint_bg_color
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 2.0, fill);
    let total: f32 = cells.iter().map(|(_, w)| *w).sum();
    let mut x = rect.left();
    for (index, (text, fraction)) in cells.iter().enumerate() {
        let width = rect.width() * fraction / total;
        let cell = egui::Rect::from_min_max(
            egui::pos2(x + 4.0, rect.top() + 3.0),
            egui::pos2(x + width - 4.0, rect.bottom() - 3.0),
        );
        let text = if text.is_empty() {
            egui::RichText::new("-").weak()
        } else {
            if cells.len() == 2 && index == 1 {
                egui::RichText::new(*text).weak()
            } else {
                egui::RichText::new(*text)
            }
        };
        let text = if selected {
            text.color(ui.visuals().selection.stroke.color)
        } else {
            text
        };
        let text = if cells.len() == 5 && index == 1 {
            text.monospace()
        } else {
            text
        };
        if cells.len() == 5 && index == 1 && !cells[index].0.is_empty() {
            ui.painter().rect_stroke(
                cell,
                2.0,
                ui.visuals().widgets.noninteractive.bg_stroke,
                egui::StrokeKind::Inside,
            );
        }
        ui.push_id((&id, index), |ui| {
            ui.put(
                cell,
                egui::Label::new(text)
                    .truncate()
                    .halign(if cells.len() == 2 && index == 1 {
                        egui::Align::Max
                    } else {
                        egui::Align::Min
                    }),
            );
        });
        x += width;
    }
    response
}

pub(crate) fn footer(ui: &mut egui::Ui, state: &mut PreferencesState) {
    if state.operation_tab != OperationCustomizeTab::Input {
        return;
    }
    let input = state.operation_view.input.clone();
    if input == Input::Keyboard {
        if let Ok(Some(chord)) = crate::keymap::parse_chord_for_action(
            KeyAction::GlobalOpenFolder,
            &state.operation_view.key_input,
        ) {
            if ui.button("このキーをすべての場所で既定に戻す").clicked() {
                model::reset_key(&mut state.settings.keymap, chord);
            }
        }
    }
    if matches!(input, Input::Button(_) | Input::Ring(_) | Input::Gesture(_)) {
        if ui
            .button(format!("{}を全部の画面で既定に戻す", input.label()))
            .clicked()
        {
            model::reset_input(
                &mut state.settings.ring_shortcuts,
                &input,
                state.assignment_screens,
            );
        }
    }
}
