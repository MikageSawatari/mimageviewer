//! Shared RAW preferences and loading presentation, also used by UI snapshots.
use crate::raw::RawBrightness;

pub(crate) const RAW_BLOCKED_PREVIEW_NOTICE: &str =
    "この RAW 形式は現像に対応していません（埋め込みプレビューを表示中）";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RawLoadingStatus {
    Queued,
    Reading,
    Developing(u8),
    Unsupported,
    Failed,
    SourceFailed,
    BlockedPreview,
}

impl RawLoadingStatus {
    pub(crate) fn progress(self) -> Option<Option<f32>> {
        match self {
            Self::Queued | Self::Reading => Some(None),
            Self::Developing(p) => Some(Some(p as f32 / 100.0)),
            _ => None,
        }
    }
    pub(crate) fn label(self) -> String {
        match self {
            Self::BlockedPreview => RAW_BLOCKED_PREVIEW_NOTICE.into(),
            Self::Queued => "RAW 現像待ち".into(),
            Self::Reading => "RAW 読み込み中".into(),
            Self::Developing(percent) => format!("RAW 現像中 {percent}%"),
            Self::Unsupported => "この RAW 形式は現像に対応していません".into(),
            Self::Failed => "RAW の現像に失敗しました".into(),
            Self::SourceFailed => "RAW を読み込めませんでした".into(),
        }
    }
}

pub(crate) fn draw_settings(ui: &mut egui::Ui, settings: &mut crate::settings::Settings) {
    ui.horizontal(|ui| {
        let label = ui.label("同時現像数:");
        ui.add(
            egui::DragValue::new(&mut settings.raw_develop_parallelism)
                .range(1..=crate::settings_transfer::stage1::RAW_PARALLELISM_MAX)
                .suffix(" 枚"),
        )
        .labelled_by(label.id);
    });
    ui.horizontal(|ui| {
        ui.label("明るさ:");
        ui.selectable_value(
            &mut settings.raw_brightness,
            RawBrightness::MatchPreview,
            "プレビューに合わせる",
        );
        ui.selectable_value(
            &mut settings.raw_brightness,
            RawBrightness::None,
            "補正しない",
        );
    });
    ui.label(
        egui::RichText::new("現像中の画像が多いほどメモリを使います。変更はすぐに反映されます。")
            .weak(),
    );
}

pub(crate) fn paint_loading_label(painter: &egui::Painter, rect: egui::Rect, label: &str) {
    let text_rect = painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(18.0),
        egui::Color32::from_gray(150),
    );
    crate::cvd_sim::add_indicator_obstacle(painter.ctx(), text_rect);
}

pub(crate) fn paint_processing_status_overlay(
    painter: &egui::Painter,
    image_rect: egui::Rect,
    label: &str,
) -> egui::Rect {
    let pos = egui::pos2(image_rect.min.x + 12.0, image_rect.max.y - 12.0);
    let galley = painter.layout_no_wrap(
        label.into(),
        egui::FontId::proportional(13.0),
        egui::Color32::WHITE,
    );
    paint_processing_status_galley(painter, pos, galley)
}

fn paint_processing_status_galley(
    painter: &egui::Painter,
    pos: egui::Pos2,
    galley: std::sync::Arc<egui::Galley>,
) -> egui::Rect {
    let text_rect = egui::Align2::LEFT_BOTTOM.anchor_size(pos, galley.size());
    let bg = text_rect.expand(4.0);
    painter.rect_filled(bg, 4.0, egui::Color32::from_rgba_unmultiplied(0, 0, 0, 200));
    painter.galley(text_rect.min, galley, egui::Color32::WHITE);
    crate::cvd_sim::add_indicator_obstacle(painter.ctx(), bg);
    bg
}

/// The currently displayed page wins when more than one visible page has a preview.
pub(crate) fn visible_editor_preview(
    current: usize,
    pages: impl IntoIterator<Item = (usize, Option<crate::image_decode::EmbeddedPreview>)>,
) -> Option<crate::image_decode::EmbeddedPreview> {
    let mut first = None;
    for (idx, preview) in pages {
        if let Some(preview) = preview {
            if idx == current {
                return Some(preview);
            }
            first.get_or_insert(preview);
        }
    }
    first
}
pub(crate) fn editor_preview_label(preview: crate::image_decode::EmbeddedPreview) -> String {
    let label = "縮小版を表示中";
    match preview.original {
        Some([w, h]) => format!(
            "{label} (元の大きさ {}×{})",
            crate::ui_helpers::format_count(u64::from(w)),
            crate::ui_helpers::format_count(u64::from(h))
        ),
        None => label.to_owned(),
    }
}
pub(crate) fn combined_processing_status(
    primary: Option<&str>,
    preview: Option<&str>,
) -> Option<String> {
    match (primary, preview) {
        (Some(primary), Some(preview)) => Some(format!("{primary} / {preview}")),
        (Some(label), None) | (None, Some(label)) => Some(label.to_owned()),
        (None, None) => None,
    }
}

/// The caller has already admitted the existing processing-status setting and surface.
#[cfg(test)]
pub(crate) fn paint_progress_status_overlay(
    painter: &egui::Painter,
    image_rect: egui::Rect,
    raw: Option<RawLoadingStatus>,
    fallback: &str,
    presentation: crate::ui_fullscreen::progress_style::FsProgressStyle,
    line: &mut crate::ui_fullscreen::progress_style::FsProgressLine,
    seek_top: Option<f32>,
) -> Option<egui::Rect> {
    paint_progress_status_overlay_with_preview(
        painter,
        image_rect,
        raw,
        Some(fallback),
        None,
        presentation,
        line,
        seek_top,
    )
}

pub(crate) fn paint_progress_status_overlay_with_preview(
    painter: &egui::Painter,
    mut image_rect: egui::Rect,
    raw: Option<RawLoadingStatus>,
    fallback: Option<&str>,
    preview: Option<&str>,
    presentation: crate::ui_fullscreen::progress_style::FsProgressStyle,
    line: &mut crate::ui_fullscreen::progress_style::FsProgressLine,
    seek_top: Option<f32>,
) -> Option<egui::Rect> {
    use crate::ui_fullscreen::progress_style::FsProgressStyle;
    // Embedded previews are a completed status and do not register a loading line.
    let progress = if raw.is_some() || fallback.is_some() {
        raw.map_or(Some(None), |status| status.progress())
    } else {
        None
    };
    let show_primary = progress.map_or(true, |fraction| presentation.register(line, fraction));
    let raw_label = raw.map(|status| status.label());
    let primary = if show_primary {
        raw_label.as_deref().or(fallback)
    } else {
        None
    };
    let label = combined_processing_status(primary, preview)?;
    let galley = painter.layout_no_wrap(
        label,
        egui::FontId::proportional(13.0),
        egui::Color32::WHITE,
    );
    if presentation != FsProgressStyle::Standard {
        if let Some(top) = seek_top {
            let bottom = image_rect.bottom().min(top);
            let box_top = bottom - 12.0 - galley.size().y - 4.0;
            if box_top >= image_rect.top() {
                image_rect.max.y = bottom;
            }
        }
    }
    Some(paint_processing_status_galley(
        painter,
        egui::pos2(image_rect.left() + 12.0, image_rect.bottom() - 12.0),
        galley,
    ))
}

#[cfg(test)]
mod progress_style_tests {
    use super::*;
    use crate::ui_fullscreen::progress_style::{FsProgressLine, FsProgressStyle};

    #[test]
    fn raw_status_only_moves_above_seek_when_measured_box_fits() {
        let ctx = egui::Context::default();
        let image = egui::Rect::from_min_size(egui::pos2(0.0, 10.0), egui::vec2(320.0, 180.0));
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            for raw in [
                None,
                Some(RawLoadingStatus::Developing(40)),
                Some(RawLoadingStatus::Unsupported),
                Some(RawLoadingStatus::BlockedPreview),
                Some(RawLoadingStatus::Failed),
            ] {
                for style in [
                    FsProgressStyle::Standard,
                    FsProgressStyle::LineOnly,
                    FsProgressStyle::LineAndDetails,
                ] {
                    for seek_top in [11.0, 120.0] {
                        let mut line = FsProgressLine::Empty;
                        let bg = paint_progress_status_overlay(
                            ui.painter(),
                            image,
                            raw,
                            "PDF 再レンダリング中...",
                            style,
                            &mut line,
                            Some(seek_top),
                        );
                        if style == FsProgressStyle::LineOnly
                            && raw.map_or(true, |r| r.progress().is_some())
                        {
                            assert!(bg.is_none());
                            continue;
                        }
                        let bg = bg.unwrap();
                        assert!(bg.top() >= image.top());
                        if style != FsProgressStyle::Standard && seek_top == 120.0 {
                            assert!(bg.bottom() < seek_top);
                        } else {
                            assert_eq!(bg.bottom(), image.bottom() - 8.0);
                        }
                    }
                }
            }
        });
        output.drop_without_applying_deltas();
    }

    #[test]
    fn raw_results_never_schedule_progress_animation() {
        for status in [
            RawLoadingStatus::Unsupported,
            RawLoadingStatus::BlockedPreview,
            RawLoadingStatus::Failed,
            RawLoadingStatus::SourceFailed,
        ] {
            let ctx = egui::Context::default();
            for _ in 0..5 {
                let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    let mut line = FsProgressLine::Empty;
                    assert!(
                        paint_progress_status_overlay(
                            ui.painter(),
                            ui.max_rect(),
                            Some(status),
                            "",
                            FsProgressStyle::LineOnly,
                            &mut line,
                            None
                        )
                        .is_some()
                    );
                    assert_eq!(line, FsProgressLine::Empty);
                    line.paint(&ctx, ui.max_rect());
                });
                output.drop_without_applying_deltas();
            }
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let mut line = FsProgressLine::Empty;
                paint_progress_status_overlay(
                    ui.painter(),
                    ui.max_rect(),
                    Some(status),
                    "",
                    FsProgressStyle::LineOnly,
                    &mut line,
                    None,
                );
                line.paint(&ctx, ui.max_rect());
            });
            assert!(
                output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
                    > std::time::Duration::from_secs(1)
            );
            output.drop_without_applying_deltas();
        }
    }

    #[test]
    fn raw_progress_and_results_keep_box_top_and_line_distinct() {
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0));
        for status in [
            None,
            Some(RawLoadingStatus::Queued),
            Some(RawLoadingStatus::Reading),
            Some(RawLoadingStatus::Developing(40)),
            Some(RawLoadingStatus::Unsupported),
            Some(RawLoadingStatus::BlockedPreview),
            Some(RawLoadingStatus::Failed),
            Some(RawLoadingStatus::SourceFailed),
        ] {
            for style in [
                FsProgressStyle::Standard,
                FsProgressStyle::LineOnly,
                FsProgressStyle::LineAndDetails,
            ] {
                let mut line = FsProgressLine::Empty;
                let mut bg = None;
                let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    bg = paint_progress_status_overlay(
                        ui.painter(),
                        rect,
                        status,
                        "PDF 再レンダリング中...",
                        style,
                        &mut line,
                        Some(240.0),
                    );
                });
                let progress = status.map_or(Some(None), RawLoadingStatus::progress);
                assert_eq!(
                    bg.is_some(),
                    style != FsProgressStyle::LineOnly || progress.is_none()
                );
                let expected = if style == FsProgressStyle::Standard || progress.is_none() {
                    FsProgressLine::Empty
                } else if let Some(Some(p)) = progress {
                    FsProgressLine::Determinate(p)
                } else {
                    FsProgressLine::Indeterminate
                };
                assert_eq!(line, expected);
                if style == FsProgressStyle::LineAndDetails {
                    assert!(bg.unwrap().bottom() < 240.0);
                }
                if style == FsProgressStyle::Standard {
                    assert!(bg.unwrap().bottom() > 240.0);
                }
                output.drop_without_applying_deltas();
            }
        }
    }
}

#[doc(hidden)]
pub fn draw_raw_blocked_preview_snapshot_fixture(ui: &mut egui::Ui) {
    paint_processing_status_overlay(ui.painter(), ui.max_rect(), RAW_BLOCKED_PREVIEW_NOTICE);
}

#[doc(hidden)]
pub fn draw_raw_settings_snapshot_fixture(ui: &mut egui::Ui) {
    crate::ui_dialogs::preferences::draw_raw_settings_snapshot_fixture(ui);
}

#[doc(hidden)]
pub fn draw_raw_progress_snapshot_fixture(ui: &mut egui::Ui) {
    for status in [
        RawLoadingStatus::Queued,
        RawLoadingStatus::Reading,
        RawLoadingStatus::Developing(42),
        RawLoadingStatus::Unsupported,
        RawLoadingStatus::Failed,
    ] {
        let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), 46.0));
        paint_loading_label(ui.painter(), rect, &status.label());
    }
}

#[cfg(test)]
#[test]
fn editor_visible_preview_notice_selection_and_combination() {
    use crate::image_decode::EmbeddedPreview;
    let current = EmbeddedPreview {
        original: Some([4961, 7016]),
    };
    let neighbor = EmbeddedPreview { original: None };
    assert_eq!(
        visible_editor_preview(0, [(1, Some(neighbor)), (0, Some(current))]),
        Some(current)
    );
    assert_eq!(
        visible_editor_preview(0, [(0, None), (1, Some(neighbor))]),
        Some(neighbor)
    );
    assert_eq!(visible_editor_preview(0, [(0, None)]), None);
    let notice = editor_preview_label(current);
    assert_eq!(notice, "縮小版を表示中 (元の大きさ 4,961×7,016)");
    assert_eq!(editor_preview_label(neighbor), "縮小版を表示中");
    assert_eq!(
        combined_processing_status(Some("RAW"), Some(&notice)),
        Some(format!("RAW / {notice}"))
    );
}
