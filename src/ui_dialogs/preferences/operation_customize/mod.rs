//! Operation customization: one draft, two assignment views and behavior settings.
use super::*;
use crate::assigned_route as route;
use crate::keymap::{KeyAction, OperationScreenId as Screen};
mod behavior;
mod by_input;
mod by_operation;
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
    pub screen: Option<Screen>,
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
                    state.operation_tab = tab;
                    state.command_capture_slot = None;
                }
            }
        });
    });
}
pub(crate) fn draw(ui: &mut egui::Ui, state: &mut PreferencesState, blocked: bool) {
    ui.add_enabled_ui(state.operation_view.pending.is_none(), |ui| {
        match state.operation_tab {
            OperationCustomizeTab::Commands => by_operation::draw(ui, state, blocked),
            OperationCustomizeTab::Input => by_input::draw(ui, state, blocked),
            OperationCustomizeTab::Settings => behavior::draw(ui, state),
        }
    });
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
        ui.horizontal(|ui| {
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
