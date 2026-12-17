//! Per-paint presentation and aggregation. No retained progress owner.
use crate::settings::FullscreenProgressStyle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FsProgressStyle {
    Standard,
    LineAndDetails,
    LineOnly,
}

impl FsProgressStyle {
    pub(crate) fn presentation(style: FullscreenProgressStyle, revealed: bool) -> Self {
        match (style.normalized(), revealed) {
            (FullscreenProgressStyle::Subtle, true) => Self::LineAndDetails,
            (FullscreenProgressStyle::Subtle, false) => Self::LineOnly,
            _ => Self::Standard,
        }
    }

    pub(crate) fn register(self, line: &mut FsProgressLine, fraction: Option<f32>) -> bool {
        if self != Self::Standard {
            line.register(fraction);
        }
        self != Self::LineOnly
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum FsProgressLine {
    #[default]
    Empty,
    Determinate(f32),
    Indeterminate,
}

impl FsProgressLine {
    pub(crate) fn register(&mut self, fraction: Option<f32>) {
        *self = match (*self, fraction) {
            (_, None) | (Self::Indeterminate, _) => Self::Indeterminate,
            (Self::Empty, Some(v)) => Self::Determinate(v.clamp(0.0, 1.0)),
            (Self::Determinate(old), Some(v)) => Self::Determinate(old.min(v.clamp(0.0, 1.0))),
        };
    }

    pub(crate) fn paint(self, ctx: &egui::Context, rect: egui::Rect) {
        if self == Self::Empty {
            return;
        }
        let layer = egui::LayerId::new(egui::Order::Debug, egui::Id::unique("fs_progress_line"));
        let painter = ctx.layer_painter(layer).with_clip_rect(rect);
        paint_at_phase(
            &painter,
            rect,
            self,
            ctx.input(|i| (i.time * 0.8).fract() as f32),
        );
        ctx.move_to_top(layer);
        if self == Self::Indeterminate {
            ctx.request_repaint_after(std::time::Duration::from_millis(33));
        }
    }
}

pub(crate) fn hover_in_top(
    cursor_hidden: bool,
    pointer: Option<egui::Pos2>,
    exclusion: Option<egui::Rect>,
) -> bool {
    !cursor_hidden
        && pointer.is_some_and(|p| {
            p.y < super::TOP_BAR_HOVER_Y && super::fullscreen_edge_hover_allowed(p, exclusion)
        })
}

pub(crate) fn details_revealed(
    cursor_hidden: bool,
    pointer: Option<egui::Pos2>,
    exclusion: Option<egui::Rect>,
    touch: bool,
) -> bool {
    touch || hover_in_top(cursor_hidden, pointer, exclusion)
}

pub(crate) fn detail_top(top: f32, height: f32, full: egui::Rect, bar: Option<egui::Rect>) -> f32 {
    match bar {
        Some(bar)
            if top < bar.bottom() + 8.0 && bar.bottom() + 8.0 + height <= full.bottom() - 8.0 =>
        {
            bar.bottom() + 8.0
        }
        _ => top,
    }
}

pub(crate) fn paint_at_phase(
    painter: &egui::Painter,
    full: egui::Rect,
    line: FsProgressLine,
    phase: f32,
) {
    let width = full.width();
    let track = egui::Rect::from_min_size(full.min, egui::vec2(width, 3.0));
    let (segment, offset) = match line {
        FsProgressLine::Empty => return,
        FsProgressLine::Determinate(f) => (width * f, 0.0),
        FsProgressLine::Indeterminate => {
            let segment = (width * 0.28).max(20.0).min(width);
            (segment, (width - segment) * phase)
        }
    };
    painter.rect_filled(track, 0.0, egui::Color32::from_white_alpha(40));
    painter.rect_filled(
        egui::Rect::from_min_size(
            track.min + egui::vec2(offset, 0.0),
            egui::vec2(segment, 3.0),
        ),
        0.0,
        egui::Color32::from_rgb(90, 170, 255),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_and_seek_label_independently_default_when_missing() {
        let mut payload = serde_json::to_value(crate::settings::Settings::default()).unwrap();
        payload
            .as_object_mut()
            .unwrap()
            .remove("fullscreen_progress_style");
        payload
            .as_object_mut()
            .unwrap()
            .remove("fullscreen_seek_page_label_position");
        let settings: crate::settings::Settings = serde_json::from_value(payload).unwrap();
        assert_eq!(
            settings.fullscreen_progress_style,
            FullscreenProgressStyle::Standard
        );
        assert_eq!(
            settings.fullscreen_seek_page_label_position,
            crate::settings::FullscreenSeekPageLabelPosition::FollowBar
        );
    }

    #[test]
    fn progress_style_serde_default_and_unknown() {
        for &value in FullscreenProgressStyle::all() {
            let json = serde_json::to_string(&value).unwrap();
            assert_eq!(
                serde_json::from_str::<FullscreenProgressStyle>(&json).unwrap(),
                value
            );
        }
        let unknown: FullscreenProgressStyle = serde_json::from_str("\"FutureStyle\"").unwrap();
        assert_eq!(unknown, FullscreenProgressStyle::Unknown);
        assert_eq!(unknown.normalized(), FullscreenProgressStyle::Standard);
        assert_eq!(
            crate::settings::Settings::default().fullscreen_progress_style,
            FullscreenProgressStyle::Standard
        );
    }

    #[test]
    fn progress_presentation_matrix_and_unknown() {
        for revealed in [false, true] {
            assert_eq!(
                FsProgressStyle::presentation(FullscreenProgressStyle::Standard, revealed),
                FsProgressStyle::Standard
            );
            assert_eq!(
                FsProgressStyle::presentation(FullscreenProgressStyle::Unknown, revealed),
                FsProgressStyle::Standard
            );
            assert_eq!(
                FsProgressStyle::presentation(FullscreenProgressStyle::Subtle, revealed),
                if revealed {
                    FsProgressStyle::LineAndDetails
                } else {
                    FsProgressStyle::LineOnly
                }
            );
        }
    }

    #[test]
    fn progress_aggregation_order_and_viewport_isolation() {
        for values in [
            [Some(0.8), Some(0.4), Some(0.6)],
            [Some(0.6), Some(0.8), Some(0.4)],
        ] {
            let mut a = FsProgressLine::Empty;
            let b = FsProgressLine::Empty;
            for value in values {
                a.register(value);
            }
            assert_eq!(a, FsProgressLine::Determinate(0.4));
            assert_eq!(b, FsProgressLine::Empty);
            a.register(None);
            a.register(Some(0.1));
            assert_eq!(a, FsProgressLine::Indeterminate);
        }
        let mut a = FsProgressLine::Empty;
        a.register(None);
        a.register(Some(0.4));
        assert_eq!(a, FsProgressLine::Indeterminate);
    }

    #[test]
    fn progress_details_share_top_hover_boundary_exclusion_and_touch() {
        let p = egui::pos2(10.0, 59.9);
        let exclusion = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(20.0, 60.0));
        assert!(details_revealed(false, Some(p), None, false));
        assert!(!details_revealed(true, Some(p), None, false));
        assert!(!details_revealed(false, Some(p), Some(exclusion), false));
        assert!(!details_revealed(
            false,
            Some(egui::pos2(10.0, 60.0)),
            None,
            false
        ));
        assert!(!details_revealed(false, None, None, false));
        assert!(details_revealed(true, None, Some(exclusion), true));
        // Lock is intentionally absent from the predicate's inputs.
    }

    #[test]
    fn progress_detail_top_preserves_small_window_clamp() {
        let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 200.0));
        let bar = egui::Rect::from_min_size(full.min, egui::vec2(320.0, 44.0));
        assert_eq!(detail_top(16.0, 30.0, full, None), 16.0);
        assert_eq!(detail_top(16.0, 30.0, full, Some(bar)), 52.0);
        assert_eq!(detail_top(16.0, 150.0, full, Some(bar)), 16.0);
        assert_eq!(detail_top(160.0, 20.0, full, Some(bar)), 160.0);
    }

    #[test]
    fn progress_output_matrix_only_changes_visible_output() {
        for (style, visible, expected) in [
            (FsProgressStyle::Standard, true, FsProgressLine::Empty),
            (
                FsProgressStyle::LineAndDetails,
                true,
                FsProgressLine::Indeterminate,
            ),
            (
                FsProgressStyle::LineOnly,
                false,
                FsProgressLine::Indeterminate,
            ),
        ] {
            let mut line = FsProgressLine::Empty;
            assert_eq!(style.register(&mut line, None), visible);
            assert_eq!(line, expected);
        }
    }

    #[test]
    fn progress_line_repaint_stops_after_determinate_completion_or_cancel() {
        let ctx = egui::Context::default();
        let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 200.0));
        let frame = |line: FsProgressLine| {
            let output = ctx.run_ui(egui::RawInput::default(), |_| line.paint(&ctx, full));
            let delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            output.drop_without_applying_deltas();
            delay
        };
        for _ in 0..4 {
            frame(FsProgressLine::Empty);
        }
        assert_eq!(
            frame(FsProgressLine::Indeterminate),
            std::time::Duration::from_millis(33)
        );
        for _ in 0..4 {
            frame(FsProgressLine::Determinate(0.4));
        }
        assert!(frame(FsProgressLine::Determinate(0.4)) > std::time::Duration::from_secs(1));
        assert!(frame(FsProgressLine::Empty) > std::time::Duration::from_secs(1));
    }
}
