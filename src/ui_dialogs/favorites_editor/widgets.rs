use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    Off,
    On,
    Working,
    Failed,
    Mixed,
}
impl Mark {
    pub(super) fn text(self) -> &'static str {
        match self {
            Self::Off => "オフ",
            Self::On => "オン",
            Self::Working => "作業中",
            Self::Failed => "失敗・未完了",
            Self::Mixed => "混在",
        }
    }
    pub(super) fn color(self, ui: &egui::Ui) -> egui::Color32 {
        let dark = ui.visuals().dark_mode;
        match self {
            Self::On | Self::Mixed => {
                if dark {
                    egui::Color32::from_rgb(124, 197, 127)
                } else {
                    egui::Color32::from_rgb(35, 112, 44)
                }
            }
            Self::Working => {
                if dark {
                    egui::Color32::from_rgb(238, 193, 94)
                } else {
                    egui::Color32::from_rgb(120, 78, 0)
                }
            }
            Self::Failed => {
                if dark {
                    egui::Color32::from_rgb(245, 145, 138)
                } else {
                    egui::Color32::from_rgb(176, 42, 36)
                }
            }
            Self::Off => ui.visuals().weak_text_color(),
        }
    }
    pub(super) fn paint(self, ui: &egui::Ui, center: egui::Pos2) {
        let color = self.color(ui);
        let painter = ui.painter();
        match self {
            Self::Off => {
                painter.line_segment(
                    [center - egui::vec2(4.0, 0.0), center + egui::vec2(4.0, 0.0)],
                    egui::Stroke::new(1.5, color),
                );
            }
            Self::On => {
                painter.circle_filled(center, 5.0, color);
            }
            Self::Working => {
                painter.circle_stroke(center, 4.5, egui::Stroke::new(1.8, color));
            }
            Self::Failed => {
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        center + egui::vec2(0.0, -6.0),
                        center + egui::vec2(-6.0, 5.0),
                        center + egui::vec2(6.0, 5.0),
                    ],
                    color,
                    egui::Stroke::NONE,
                ));
            }
            Self::Mixed => {
                painter.circle_stroke(center, 4.5, egui::Stroke::new(1.5, color));
                painter
                    .with_clip_rect(
                        egui::Rect::from_min_max(
                            center - egui::vec2(6.0, 6.0),
                            center + egui::vec2(0.0, 6.0),
                        )
                        .intersect(ui.clip_rect()),
                    )
                    .circle_filled(center, 4.5, color);
            }
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct IndexPresentation {
    pub mark: Mark,
    pub text: String,
}
pub(super) fn scan_presentation(
    on: bool,
    state: Option<IndexScanState>,
    count: u64,
) -> IndexPresentation {
    if !on {
        return IndexPresentation {
            mark: Mark::Off,
            text: String::new(),
        };
    }
    let (mark, title) = match state {
        None => (Mark::Working, "起動中"),
        Some(IndexScanState::Scanning) => (Mark::Working, "スキャン中"),
        Some(IndexScanState::Preparing) => (Mark::Working, "準備中"),
        Some(IndexScanState::Monitoring) => (Mark::On, "監視中"),
        Some(IndexScanState::Failed) => (Mark::Failed, "作成失敗"),
        Some(IndexScanState::Incomplete) => (Mark::Failed, "確認未完了"),
        Some(IndexScanState::Stopped) => (Mark::Failed, "確認中止"),
    };
    let text = if count == 0 {
        title.to_owned()
    } else {
        format!("{title} ({} 件)", format_count(count))
    };
    IndexPresentation { mark, text }
}
pub(super) fn similar_presentation(
    on: bool,
    progress: &crate::similar_index::IndexProgress,
) -> IndexPresentation {
    let p = similar_index_progress_presentation(on, progress);
    if !on {
        return scan_presentation(false, None, 0);
    }
    let mark = match p.inline_tone {
        SimilarIndexProgressTone::Complete => Mark::On,
        SimilarIndexProgressTone::Error => Mark::Failed,
        SimilarIndexProgressTone::Pending
            if matches!(progress, crate::similar_index::IndexProgress::Cancelled(_)) =>
        {
            Mark::Failed
        }
        _ => Mark::Working,
    };
    IndexPresentation {
        mark,
        text: p.inline_label.to_owned(),
    }
}

// The Japanese UI fonts sit high in their line box (see ui_fonts::TOOLBAR_Y_OFFSET).
// Marks next to egui labels move up, and text painted beside row-centered marks moves down.
pub(super) const TEXT_RISE: f32 = 2.5;
pub(super) const DETAIL_TEXT: f32 = 11.0;

pub(super) fn child(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
) -> egui::Ui {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child
}

pub(super) fn fixed_row(ui: &mut egui::Ui, height: f32) -> egui::Rect {
    ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    )
    .0
}
pub(super) fn slot(rect: egui::Rect, x: f32, width: f32) -> egui::Rect {
    egui::Rect::from_min_size(
        rect.min + egui::vec2(x, 0.0),
        egui::vec2(width.max(0.0), rect.height()),
    )
}
pub(super) fn text(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    value: impl Into<egui::WidgetText>,
) -> egui::Response {
    let id = ui.next_auto_id();
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    inner.set_clip_rect(rect.intersect(ui.clip_rect()));
    inner.add(egui::Label::new(value).truncate())
}
pub(super) fn text_right(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    value: impl Into<egui::WidgetText>,
) -> egui::Response {
    let id = ui.next_auto_id();
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    inner.set_clip_rect(rect.intersect(ui.clip_rect()));
    inner.add(egui::Label::new(value).truncate())
}
pub(super) fn paint_text(
    ui: &egui::Ui,
    rect: egui::Rect,
    value: &str,
    strong: bool,
    centered: bool,
) {
    let rich = egui::RichText::new(value);
    let rich = if strong { rich.strong() } else { rich };
    let mut job = std::sync::Arc::unwrap_or_clone(egui::WidgetText::from(rich).into_layout_job(
        ui.style(),
        egui::FontSelection::Default,
        egui::Align::Center,
    ));
    job.wrap.max_width = rect.width().max(0.0);
    job.wrap.max_rows = 1;
    let galley = ui.painter().layout_job(job);
    let x = if centered {
        rect.center().x - galley.size().x / 2.0
    } else {
        rect.left()
    };
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let pos = egui::pos2(x, rect.center().y - galley.size().y / 2.0 + TEXT_RISE);
    if strong {
        // egui's RichText::strong changes color only. Embolden the selected row using the existing font.
        painter.galley(
            pos + egui::vec2(0.45, 0.0),
            galley.clone(),
            ui.visuals().strong_text_color(),
        );
    }
    painter.galley(pos, galley, ui.visuals().text_color());
}

pub(super) fn heading(ui: &mut egui::Ui, title: &str) -> egui::Response {
    let rect = fixed_row(ui, 23.0);
    heading_at(ui, rect, title)
}

pub(super) fn heading_at(ui: &mut egui::Ui, rect: egui::Rect, title: &str) -> egui::Response {
    let mut inner = child(ui, rect, ("heading", title));
    let response = inner.label(egui::RichText::new(title).strong());
    ui.painter().line_segment(
        [
            egui::pos2(response.rect.right() + 8.0, rect.center().y - TEXT_RISE),
            egui::pos2(rect.right(), rect.center().y - TEXT_RISE),
        ],
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
    response
}

/// A fixed-size button with a centered, single-line caption.
pub(super) fn button_at(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    enabled: bool,
    caption: &str,
) -> egui::Response {
    let mut inner = child(ui, rect, id);
    let size = egui::vec2(rect.width(), rect.height() - 2.0);
    inner
        .add_enabled_ui(enabled, |ui| {
            ui.add_sized(
                size,
                egui::Button::new(caption).wrap_mode(egui::TextWrapMode::Extend),
            )
        })
        .inner
}

// Shared for every favorite-level on/off setting. Fixed slots even when the value is mixed.
pub(super) const SWITCH_WIDTH: f32 = 318.0;
pub(super) fn draw_switch(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    title: &str,
    on: usize,
    total: usize,
    help: &str,
) -> Option<bool> {
    draw_switch_with_extra(ui, rect, title, on, total, help, 0.0)
}

pub(super) fn draw_switch_with_extra(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    title: &str,
    on: usize,
    total: usize,
    help: &str,
    extra: f32,
) -> Option<bool> {
    text(ui, slot(rect, 0.0, 122.0 + extra), title).on_hover_text(help);
    let (mark, label) = if on == 0 {
        (Mark::Off, "オフ".to_owned())
    } else if on == total {
        (Mark::On, "オン".to_owned())
    } else {
        (Mark::Mixed, format!("混在 ({on}/{total})"))
    };
    mark.paint(
        ui,
        slot(rect, 122.0 + extra, 14.0).center() - egui::vec2(0.0, TEXT_RISE),
    );
    text(ui, slot(rect, 138.0 + extra, 88.0), &label).on_hover_text(&label);
    let mut result = None;
    for (value, x, caption) in [(true, 228.0, "オン"), (false, 273.0, "オフ")] {
        let enabled = total > 0 && if value { on != total } else { on != 0 };
        let response = button_at(
            ui,
            slot(rect, x + extra, 42.0),
            (title, value),
            enabled,
            caption,
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, enabled, format!("{title}を{caption}"))
        });
        if response.clicked() {
            result = Some(value);
        }
    }
    result
}
