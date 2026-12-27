//! Shared assignment calculations and the operation customization screen.
use super::*;
use crate::assigned_route as route;
use crate::keymap::{KeyAction, OperationScreenId as Screen};
mod candidates;
mod catalog;
pub(crate) mod change;
pub(crate) mod controls;
mod families;
mod key_status;
pub mod model;
mod right_drag;
mod row_owner;
pub(crate) mod screen;
#[cfg(test)]
mod tests;
use model::Input;
fn access(response: &egui::Response, label: impl Into<String>) {
    let label = label.into();
    crate::ui_helpers::set_accessibility_label_with(response, || label);
}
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
    Segments(&'a [(String, bool)]),
    WarningKeys(&'a [String], &'a [String]),
}
#[derive(Clone, Copy)]
struct Cell<'a> {
    text: &'a str,
    weight: f32,
    suffix: Option<&'a str>,
    kind: CellKind<'a>,
}
impl<'a> Cell<'a> {
    fn new(text: &'a str, weight: f32) -> Self {
        Self {
            text,
            weight,
            suffix: None,
            kind: CellKind::Text,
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
}
fn paint_cells(ui: &egui::Ui, rect: egui::Rect, cells: &[Cell<'_>], selected: bool, header: bool) {
    let total: f32 = cells.iter().map(|c| c.weight).sum();
    let mut x = rect.left();
    for c in cells {
        let width = rect.width() * c.weight / total;
        let area = egui::Rect::from_min_max(
            egui::pos2(x + 4.0, rect.top() + 2.0),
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
            let right = false;
            let color = if c.text.is_empty() { weak } else { normal };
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

fn drag_context_label(context: RightDragContext) -> &'static str {
    if context == RightDragContext::EditMode {
        "編集画面"
    } else {
        context.label()
    }
}
