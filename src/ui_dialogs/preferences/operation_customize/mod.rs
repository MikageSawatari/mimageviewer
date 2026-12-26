//! Operation customization: one draft, two assignment views and behavior settings.
use super::*;
use crate::assigned_route as route;
use crate::keymap::{KeyAction, OperationScreenId as Screen};
mod cache;
pub(crate) mod change;
mod edit;
#[cfg(test)]
pub(crate) use edit::open_selected_key_edit;
pub(crate) use edit::{OperationEdit, close_edit, finish_key_edit, open_key_edit};
mod behavior;
mod by_input;
pub(in crate::ui_dialogs::preferences) mod by_operation;
mod candidates;
pub(crate) mod controls;
mod families;
mod key_status;
pub mod model;
mod right_drag;
mod row_owner;
pub(crate) mod screen;
use right_drag::{right_drag_context, right_drag_status};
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
    pub peer_notice: Option<String>,
    pub open_families: std::collections::BTreeSet<usize>,
    pub filters: edit::Filters,
    pub cache: cache::DraftCache,
    pub keyboard_diagram_open: bool,
    pub input: Input,
    pub input_screen: Option<Screen>,
    pub key_input: String,
    pub reveal_selected: bool,
    pub reset_confirm: bool,
    pub selected: Option<controls::OperationOverviewTarget>,
    pub targets: Vec<Screen>,
    pub rows: Option<by_operation::Rows>,
    pub candidates: Option<candidates::Cache>,
    pub candidate_order: Option<candidates::CandidateOrder>,
    pub share_requested: bool,
    pub expanded_screens: bool,
    pub expanded_gestures: bool,
}
pub(crate) fn tabs(ui: &mut egui::Ui, state: &mut PreferencesState) {
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.horizontal(|ui| {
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
                if ui.add(egui::Button::new(text).selected(selected)).clicked() {
                    change_tab(state, tab);
                }
            }
        });
    });
}
pub(crate) fn draw(ui: &mut egui::Ui, state: &mut PreferencesState, blocked: bool) {
    state.refresh_operation_revision();
    state.operation_view.cache.in_operation_render = true;
    let filters = edit::Filters::read(state);
    let previous_key = state.operation_edit.key_action();
    let previous_input = (
        state.operation_view.input.clone(),
        state.operation_view.input_screen,
    );
    if matches!(&state.operation_edit, OperationEdit::Keys(k) if k.original != state.settings.keymap)
    {
        close_edit(state);
    }
    if !state.operation_edit.key_open() {
        if let Some(error) = &state.command_edit_error {
            let content_width = scroll_content_width(ui);
            egui::ScrollArea::vertical()
                .id_salt("operation_reset_details")
                .max_height(96.0)
                .show(ui, |ui| {
                    ui.set_max_width(content_width);
                    align_wrapping_content(ui);
                    for line in error.lines() {
                        ui.label(line);
                    }
                });
        }
    }
    match state.operation_tab {
        OperationCustomizeTab::Commands => by_operation::draw(ui, state),
        OperationCustomizeTab::Input => by_input::draw(ui, state),
        OperationCustomizeTab::Settings => {
            let content_width = scroll_content_width(ui);
            egui::ScrollArea::vertical()
                .scroll_source(egui::scroll_area::ScrollSource {
                    drag: egui::scroll_area::DragScroll::Always,
                    ..Default::default()
                })
                .id_salt("operation_behavior")
                .show(ui, |ui| {
                    ui.set_max_width(content_width);
                    align_wrapping_content(ui);
                    behavior::draw(ui, state);
                });
        }
    }
    if previous_input
        != (
            state.operation_view.input.clone(),
            state.operation_view.input_screen,
        )
    {
        ui.ctx().request_repaint();
    }
    filters.finish(state, previous_key);
    edit::capture(ui.ctx(), state, blocked);
    state.operation_view.cache.in_operation_render = false;
}

pub(crate) fn confirmation(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
) -> egui::scroll_area::ScrollAreaOutput<()> {
    let height = (ui.available_height() - 38.0).max(0.0);
    let content_width = scroll_content_width(ui);
    let output = egui::ScrollArea::vertical()
        .min_scrolled_height(0.0)
        .id_salt("assignment_confirmation")
        .max_height(height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.set_max_width(content_width);
            align_wrapping_content(ui);
            confirmation_body(ui, state);
        });
    confirmation_buttons(ui, state);
    output
}

pub(crate) fn confirmation_body(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let Some(p) = state.operation_edit.proposal().cloned() else {
        return;
    };
    ui.heading(format!(
        "{}{}",
        p.input.title(),
        if p.grouped {
            "をまとめて設定しますか"
        } else {
            "の割り当てを入れ替えますか"
        }
    ));
    for change in &p.changes {
        if !p.removals.is_empty() {
            ui.label(format!(
                "この形では次から〈{}〉が働きます",
                row_owner::label(
                    &change.after,
                    row_owner::label_screen(
                        &change.after,
                        if p.grouped {
                            model::CandidateTarget::Grouped
                        } else {
                            change.screen.into()
                        },
                        p.input.kind(),
                        &p.opened
                    )
                )
            ));
        }
    }
    table_header(ui, &[("画面", 0.18), ("今の操作", 0.34), ("変更後", 0.48)]);
    for (i, c) in p.changes.iter().enumerate() {
        let before = row_owner::label(&c.before, c.screen);
        let mut after = row_owner::label(&c.after, c.screen);
        if let Ok(r) =
            route::assigned_route(&c.after, c.screen, p.input.kind(), &p.opened).execution
        {
            if r.condition != route::Condition::Always {
                after = format!("{} ({})", after, r.condition.inline_message());
            }
        }
        table_row(
            ui,
            ("change", i),
            &format!("{}: {} → {}", c.screen.label(), before, after),
            false,
            i % 2 == 1,
            &[
                Cell::new(c.screen.label(), 0.18),
                Cell::new(&before, 0.34),
                Cell::new(&after, 0.48),
            ],
        );
    }
    for (i, (screen, reason)) in p.unchanged.iter().enumerate() {
        let before = model::resolved(
            &state.settings.ring_shortcuts,
            *screen,
            &p.input,
            state.assignment_screens,
        )
        .action;
        let before = row_owner::label(&before, *screen);
        let unchanged = format!("変わりません ({})", reason.short());
        table_row(
            ui,
            ("unchanged", i),
            &format!("{}: {} / {}", screen.label(), before, unchanged),
            false,
            i % 2 == 1,
            &[
                Cell::new(screen.label(), 0.18),
                Cell::new(&before, 0.34),
                Cell::new(&unchanged, 0.48).kind(CellKind::Weak),
            ],
        )
        .on_hover_text(format!(
            "{}: {} / {}",
            screen.label(),
            before,
            reason.full()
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
}

pub(crate) fn confirmation_buttons(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let Some(p) = state.operation_edit.proposal().cloned() else {
        return;
    };
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("やめる").clicked() {
                close_edit(state);
            }
            if ui
                .button(if p.grouped {
                    "変更する"
                } else {
                    "入れ替える"
                })
                .clicked()
            {
                if let Some(p) = state.operation_edit.take_proposal() {
                    p.apply_to_draft(state);
                }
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
    if !finish_key_edit(state) {
        return;
    }
    close_edit(state);
    let p = model::Proposal::new(
        &state.settings.ring_shortcuts,
        input,
        action,
        targets,
        state.assignment_screens,
        grouped,
    );
    if p.needs_confirmation() {
        state.operation_edit.set_proposal(Some(p));
    } else {
        p.apply_to_draft(state);
    }
}
fn access(response: &egui::Response, label: impl Into<String>) {
    let label = label.into();
    crate::ui_helpers::set_accessibility_label_with(response, || label);
}

#[derive(Clone, Debug)]
pub(crate) enum GestureDestination {
    Legacy(RightDragContext),
    Grouped,
    Screen(Screen),
    Assign {
        targets: Vec<Screen>,
        action: RingActionId,
    },
}
impl OperationMouseGestureRecorder {
    #[cfg(test)]
    pub(crate) fn context(&self) -> Option<RightDragContext> {
        match &self.destination {
            GestureDestination::Legacy(c) => Some(*c),
            GestureDestination::Screen(s) => Some(right_drag_context(*s)),
            GestureDestination::Grouped => None,
            GestureDestination::Assign { targets, .. } => {
                if targets.len() == 1 {
                    Some(right_drag_context(targets[0]))
                } else {
                    None
                }
            }
        }
    }
    pub(crate) fn destination_label(&self) -> String {
        match &self.destination {
            GestureDestination::Legacy(RightDragContext::EditMode) => "編集画面で共通".into(),
            GestureDestination::Legacy(c) => drag_context_label(*c).into(),
            GestureDestination::Screen(s) => s.label().into(),
            GestureDestination::Grouped => "一覧・画像・動画".into(),
            GestureDestination::Assign { targets, .. } => targets
                .iter()
                .map(|s| s.label())
                .collect::<Vec<_>>()
                .join("・"),
        }
    }
}

pub(crate) fn change_tab(state: &mut PreferencesState, tab: OperationCustomizeTab) {
    if state.operation_tab == tab {
        return;
    }
    if !finish_key_edit(state) {
        return;
    }
    close_edit(state);
    state.operation_view.reset_confirm = false;
    state.operation_tab = tab;
}

/// Galley cache rounds wrapping widths to whole points, independently of DPI.
fn point_width(width: f32, round_up: bool) -> f32 {
    if round_up {
        width.max(0.0).ceil()
    } else {
        width.max(0.0).floor()
    }
}

/// Reserve the whole slot in a wrapping row; align only its label inside it.
fn left_centered_label(ui: &mut egui::Ui, size: egui::Vec2, label: egui::Label) -> egui::Response {
    let (_, rect) = ui.allocate_space(size);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.add(label)
}

/// Stable space for a vertical bar, even while the bar is absent.
fn scroll_content_width(ui: &egui::Ui) -> f32 {
    point_width(
        ui.available_width() - ui.spacing().scroll.allocated_width(),
        false,
    )
}

fn operation_scroll_style() -> egui::style::ScrollStyle {
    let mut scroll = pref_panel_scroll_style();
    scroll.floating_allocated_width = scroll.allocated_width();
    scroll.floating_width = scroll.bar_width;
    scroll.floating = true;
    scroll.dormant_handle_opacity = 1.0;
    scroll.active_handle_opacity = 1.0;
    scroll.interact_handle_opacity = 1.0;
    scroll.dormant_background_opacity = 1.0;
    scroll.active_background_opacity = 1.0;
    scroll.interact_background_opacity = 1.0;
    scroll
}

/// Call before widgets, inside a ScrollArea or Frame after its bar/margins are deducted.
fn align_wrapping_content(ui: &mut egui::Ui) {
    let width = point_width(ui.available_width(), false);
    ui.set_max_width(width);
}

pub(crate) const ROW_HEIGHT: f32 = 28.0;
pub(crate) fn row_step(ui: &egui::Ui) -> f32 {
    ROW_HEIGHT + ui.spacing().item_spacing.y
}

fn paint_colored_text(
    ui: &egui::Ui,
    rect: egui::Rect,
    text: &str,
    color: egui::Color32,
    right: bool,
    mono: bool,
) {
    let font = if mono {
        egui::TextStyle::Monospace.resolve(ui.style())
    } else {
        egui::TextStyle::Body.resolve(ui.style())
    };
    let mut job =
        egui::text::LayoutJob::simple(text.to_owned(), font, color, rect.width().max(0.0));
    job.wrap.max_rows = 1;
    let galley = ui.painter().layout_job(job);
    let x = if right {
        rect.right() - galley.size().x
    } else {
        rect.left()
    };
    ui.painter()
        .with_clip_rect(ui.clip_rect().intersect(rect))
        .galley(
            egui::pos2(x, rect.center().y - galley.size().y * 0.5),
            galley,
            color,
        );
}
#[derive(Clone, Copy)]
enum CellKind<'a> {
    Text,
    Weak,
    RightWeak,
    Segments(&'a [(String, bool)]),
    WarningKeys(&'a [String], &'a [String]),
}
#[derive(Clone, Copy)]
struct Cell<'a> {
    text: &'a str,
    weight: f32,
    suffix: Option<&'a str>,
    kind: CellKind<'a>,
    inset: f32,
}
impl<'a> Cell<'a> {
    fn new(text: &'a str, weight: f32) -> Self {
        Self {
            text,
            weight,
            suffix: None,
            kind: CellKind::Text,
            inset: 0.0,
        }
    }
    fn suffix(mut self, suffix: Option<&'a str>) -> Self {
        self.suffix = suffix;
        self
    }
    fn kind(mut self, kind: CellKind<'a>) -> Self {
        self.kind = kind;
        self
    }
    fn inset(mut self, inset: f32) -> Self {
        self.inset = inset;
        self
    }
}
fn paint_cells(ui: &egui::Ui, rect: egui::Rect, cells: &[Cell<'_>], selected: bool, header: bool) {
    let total: f32 = cells.iter().map(|c| c.weight).sum();
    let mut x = rect.left();
    for c in cells {
        let width = rect.width() * c.weight / total;
        let area = egui::Rect::from_min_max(
            egui::pos2(x + 4.0 + c.inset, rect.top() + 2.0),
            egui::pos2(x + width - 4.0, rect.bottom() - 2.0),
        );
        let normal = if selected {
            ui.visuals().selection.stroke.color
        } else if header {
            ui.visuals().strong_text_color()
        } else {
            ui.visuals().text_color()
        };
        let weak = if selected || header {
            normal
        } else {
            ui.visuals().weak_text_color()
        };
        if let CellKind::Segments(parts) = c.kind {
            let mut job = egui::text::LayoutJob::default();
            job.wrap.max_width = point_width(area.width(), false);
            job.wrap.max_rows = 1;
            if parts.is_empty() {
                job.append(
                    "-",
                    0.0,
                    egui::TextFormat {
                        font_id: egui::TextStyle::Body.resolve(ui.style()),
                        color: weak,
                        ..Default::default()
                    },
                );
            }
            for (text, active) in parts {
                let color = if *active {
                    normal
                } else if selected {
                    normal.gamma_multiply(0.7)
                } else {
                    ui.visuals().weak_text_color()
                };
                job.append(
                    text,
                    0.0,
                    egui::TextFormat {
                        font_id: egui::TextStyle::Body.resolve(ui.style()),
                        color,
                        ..Default::default()
                    },
                );
            }
            let galley = ui.painter().layout_job(job);
            ui.painter()
                .with_clip_rect(ui.clip_rect().intersect(area))
                .galley(
                    egui::pos2(area.left(), area.center().y - galley.size().y * 0.5),
                    galley,
                    normal,
                );
        } else if let CellKind::WarningKeys(keys, _) = c.kind {
            let mut kx = area.left();
            for key in keys {
                let warning =
                    matches!(c.kind,CellKind::WarningKeys(_,warnings) if warnings.contains(key));
                let key_color = if warning && !selected {
                    ui.visuals().warn_fg_color
                } else {
                    normal
                };
                let kw = ui
                    .painter()
                    .layout_no_wrap(
                        key.clone(),
                        egui::TextStyle::Monospace.resolve(ui.style()),
                        normal,
                    )
                    .size()
                    .x
                    + 8.0;
                if kx + kw > area.right() {
                    paint_colored_text(
                        ui,
                        egui::Rect::from_min_max(egui::pos2(kx, area.top()), area.max),
                        "…",
                        if warning { key_color } else { weak },
                        false,
                        false,
                    );
                    break;
                }
                let chip = egui::Rect::from_min_size(
                    egui::pos2(kx, area.top()),
                    egui::vec2(kw, area.height()),
                );
                let stroke = if warning {
                    egui::Stroke::new(1.0, ui.visuals().warn_fg_color)
                } else if selected {
                    egui::Stroke::new(1.0, normal)
                } else {
                    ui.visuals().widgets.noninteractive.bg_stroke
                };
                ui.painter()
                    .rect_stroke(chip, 2.0, stroke, egui::StrokeKind::Inside);
                paint_colored_text(ui, chip.shrink(3.0), key, key_color, false, true);
                kx += kw + 4.0;
            }
            if keys.is_empty() {
                paint_colored_text(ui, area, "-", weak, false, false);
            }
        } else if let Some(suffix) = c.suffix {
            let suffix_width = ui
                .painter()
                .layout_no_wrap(
                    suffix.to_owned(),
                    egui::TextStyle::Body.resolve(ui.style()),
                    weak,
                )
                .size()
                .x
                .min(area.width() * 0.60);
            let name_width = ui
                .painter()
                .layout_no_wrap(
                    c.text.to_owned(),
                    egui::TextStyle::Body.resolve(ui.style()),
                    normal,
                )
                .size()
                .x
                .min((area.width() - suffix_width - 8.0).max(0.0));
            let split = area.left() + name_width;
            paint_colored_text(
                ui,
                egui::Rect::from_min_max(area.min, egui::pos2(split, area.bottom())),
                c.text,
                normal,
                false,
                false,
            );
            paint_colored_text(
                ui,
                egui::Rect::from_min_max(egui::pos2(split + 4.0, area.top()), area.max),
                suffix,
                weak,
                false,
                false,
            );
        } else {
            let right = matches!(c.kind, CellKind::RightWeak);
            let color =
                if matches!(c.kind, CellKind::Weak | CellKind::RightWeak) || c.text.is_empty() {
                    weak
                } else {
                    normal
                };
            if !(right && c.text.is_empty()) {
                paint_colored_text(
                    ui,
                    area,
                    if c.text.is_empty() { "-" } else { c.text },
                    color,
                    right,
                    false,
                );
            }
        }
        x += width;
    }
}
fn table_header(ui: &mut egui::Ui, cells: &[(&str, f32)]) {
    let cells: Vec<_> = cells
        .iter()
        .map(|(text, weight)| Cell::new(text, *weight))
        .collect();
    table_header_cells(ui, &cells);
}
fn table_header_cells(ui: &mut egui::Ui, cells: &[Cell<'_>]) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_HEIGHT),
        egui::Sense::hover(),
    );
    paint_cells(ui, rect, cells, false, true);
    ui.painter().hline(
        rect.x_range(),
        rect.bottom(),
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
}
fn table_row(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    name: &str,
    selected: bool,
    stripe: bool,
    cells: &[Cell<'_>],
) -> egui::Response {
    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), ROW_HEIGHT));
    let response = ui.interact(rect, ui.make_persistent_id(id), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::accesskit::Role::Button,
            ui.is_enabled(),
            selected,
            name,
        )
    });
    access(&response, name);
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_description(
            cells
                .iter()
                .map(|c| match c.kind {
                    CellKind::WarningKeys(keys, _) => keys.join(" / "),
                    _ => c
                        .suffix
                        .map(|suffix| format!("{} / {}", c.text, suffix))
                        .unwrap_or_else(|| c.text.to_owned()),
                })
                .collect::<Vec<_>>()
                .join(" / "),
        );
    });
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
    paint_cells(ui, rect, cells, selected, false);
    response
}

pub(crate) fn cancel_capture(state: &mut PreferencesState) {
    close_edit(state);
}
pub(crate) const DIALOG_SIZE: egui::Vec2 = egui::vec2(900.0, 860.0);
// Drawing returns an intent: MeasuredFooter also draws this during sizing.
pub(crate) fn footer(ui: &mut egui::Ui, state: &PreferencesState) -> bool {
    if state.operation_edit.proposal().is_some()
        || state.operation_tab != OperationCustomizeTab::Input
    {
        return false;
    }
    let input = &state.operation_view.input;
    let label = if *input == Input::Keyboard {
        crate::keymap::parse_chord_for_action(
            KeyAction::GlobalOpenFolder,
            &state.operation_view.key_input,
        )
        .ok()
        .flatten()
        .map(|_| "このキーをすべての画面で既定に戻す".to_owned())
    } else if let Input::EditCommon(pattern) = input {
        Some(format!(
            "編集画面で共通の{}を既定に戻す",
            crate::ring_shortcut::format_mouse_gesture_pattern(pattern)
        ))
    } else if matches!(input, Input::Button(_) | Input::Ring(_) | Input::Gesture(_)) {
        Some(format!(
            "{}{}を全部の画面で既定に戻す",
            input.title(),
            if matches!(input, Input::Gesture(_)) {
                " "
            } else {
                ""
            }
        ))
    } else {
        None
    };
    label.is_some_and(|label| ui.button(label).clicked())
}
pub(crate) fn apply_footer_intent(state: &mut PreferencesState, reset: bool) {
    if !reset || !finish_key_edit(state) {
        return;
    }
    let input = state.operation_view.input.clone();
    if input == Input::Keyboard {
        if let Ok(Some(chord)) = crate::keymap::parse_chord_for_action(
            KeyAction::GlobalOpenFolder,
            &state.operation_view.key_input,
        ) {
            let errors = model::reset_key(&mut state.settings.keymap, chord);
            close_edit(state);
            state.command_edit_error = (!errors.is_empty()).then(|| errors.join("\n"));
        }
    } else {
        close_edit(state);
        model::reset_input(
            &mut state.settings.ring_shortcuts,
            &input,
            state.assignment_screens,
        );
    }
}

fn drag_context_label(context: RightDragContext) -> &'static str {
    if context == RightDragContext::EditMode {
        "編集画面"
    } else {
        context.label()
    }
}
pub(super) fn apply_button(ui: &mut egui::Ui, state: &PreferencesState) -> egui::Response {
    ui.add_enabled(
        state.operation_edit.proposal().is_none(),
        egui::Button::new("  OK  "),
    )
}

fn filter_slot<R>(
    ui: &mut egui::Ui,
    width: f32,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    ui.allocate_ui_with_layout(
        egui::vec2(width, 32.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_size(egui::vec2(width, 32.0));
            ui.set_max_width(width);
            contents(ui)
        },
    )
}

/// Production layout, shared by image fixtures and the real dialog.
pub(crate) fn contents(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    keyboard_capture_blocked: bool,
) -> (bool, bool, bool) {
    draw_operation_customize_tabs(ui, state);
    ui.separator();

    let footer = crate::ui_dialogs::measured_footer::MeasuredFooter::new(ui, |ui| {
        draw_operation_customize_footer(ui, state)
    });
    let available = ui.available_size();
    let main_height = footer.body_height_at_least(ui, 140.0);
    let panel_size = egui::vec2(available.x, main_height);
    ui.allocate_ui_with_layout(panel_size, egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.set_min_size(panel_size);
        ui.set_max_size(panel_size);
        ui.spacing_mut().scroll = operation_scroll_style();
        #[cfg(test)]
        super::footer_state_tests::body_input(ui, state, true);
        draw_operation_customize_page(ui, state, keyboard_capture_blocked);
        crate::ui_dialogs::measured_footer::MeasuredFooter::record_body_end(ui);
    });

    let intent = footer.show(ui, |ui| draw_operation_customize_footer(ui, state));
    intent
}

pub(super) fn overlap_messages(
    keymap: &crate::keymap::Keymap,
    conflicts: &[crate::keymap::BindingConflict],
) -> std::collections::HashMap<(KeyAction, crate::keymap::Chord), String> {
    let targets: HashSet<_> = conflicts
        .iter()
        .flat_map(|c| {
            std::iter::once((c.action, c.chord)).chain(c.other_action.map(|a| (a, c.chord)))
        })
        .collect();
    targets
        .into_iter()
        .filter_map(|(action, chord)| {
            key_status::overlap_message(keymap, conflicts, action, chord)
                .map(|m| ((action, chord), m))
        })
        .collect()
}
