//! Geometry assertions shared by headless lib and snapshot tests.
//! A PNG records appearance; it cannot decide whether scrolling was necessary.

#[derive(Clone, Copy, Debug)]
pub(crate) struct ScrollLayout {
    pub inner: egui::Rect,
    pub content: egui::Vec2,
    pub offset: egui::Vec2,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum HeightExpectation {
    Fits,
    Scrolls,
}

/// Measure the content Ui and egui's full-width scrollbar interaction target.
/// `ScrollAreaOutput::inner_rect` is a viewport, not a content/widget bound.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ScrollGutter {
    pub content: egui::Rect,
    pub bar: Option<egui::Rect>,
}

impl ScrollGutter {
    pub fn assert_reserved_width(scroll: &egui::style::ScrollStyle) {
        assert!(
            scroll.floating_allocated_width >= scroll.bar_inner_margin + scroll.bar_width,
            "floating scrollbar reservation must include its inner margin and full bar width"
        );
    }

    pub fn from_output(
        ctx: &egui::Context,
        output: &egui::scroll_area::ScrollAreaOutput<egui::Rect>,
    ) -> Self {
        Self {
            content: output.inner,
            // scroll_area.rs uses a usize axis index for the interaction ID.
            bar: ctx.read_response(output.id.with(1_usize)).map(|r| r.rect),
        }
    }

    /// Call after layout has settled. The first pass discovers overflow; the
    /// following pass allocates the scrollbar's width before laying out widgets.
    pub fn assert_no_overlap(self, pixels_per_point: f32) {
        let bar = self.bar.expect("fixture must show a vertical scrollbar");
        assert!(self.content.is_finite() && bar.is_positive());
        assert!(
            self.content.right() <= bar.left() + 1.0 / pixels_per_point,
            "content overlaps vertical scrollbar: {self:?}"
        );
    }
}

impl ScrollLayout {
    pub fn from_output<R>(output: &egui::scroll_area::ScrollAreaOutput<R>) -> Self {
        Self {
            inner: output.inner_rect,
            content: output.content_size,
            offset: output.state.clamped_offset(),
        }
    }

    // One physical pixel allows egui's rounding without hiding row spacing errors.
    fn tolerance(pixels_per_point: f32) -> f32 {
        1.0 / pixels_per_point
    }

    pub fn assert_height(
        self,
        expected: HeightExpectation,
        bounds: egui::Rect,
        pixels_per_point: f32,
    ) {
        let tolerance = Self::tolerance(pixels_per_point);
        assert!(self.inner.is_positive(), "empty scroll viewport: {self:?}");
        assert!(
            bounds.expand(tolerance).contains_rect(self.inner),
            "viewport outside panel/screen: {self:?}, bounds={bounds:?}"
        );
        assert!(
            self.content.y.is_finite() && self.offset.y.is_finite(),
            "invalid layout: {self:?}"
        );
        match expected {
            HeightExpectation::Fits => {
                assert!(
                    self.content.y <= self.inner.height() + tolerance,
                    "unnecessary vertical scrolling: {self:?}, excess={}",
                    self.content.y - self.inner.height()
                );
                assert!(
                    self.offset.y.abs() <= tolerance,
                    "fitting content retained a scroll offset: {self:?}"
                );
            }
            HeightExpectation::Scrolls => {
                assert!(
                    self.content.y > self.inner.height() + tolerance,
                    "fixture must overflow the constrained viewport: {self:?}"
                );
            }
        }
    }

    /// Call after actual wheel/drag input, not after setting ScrollArea state directly.
    /// Positive offset and the content's bottom in view prove clipped rows remain reachable.
    pub fn assert_scrolled_to_end(self, before: Self, pixels_per_point: f32) {
        let tolerance = Self::tolerance(pixels_per_point);
        assert!(
            self.offset.y > before.offset.y + tolerance,
            "scroll input did not advance: before={before:?}, after={self:?}"
        );
        let max_offset = (self.content.y - self.inner.height()).max(0.0);
        assert!(
            (self.offset.y - max_offset).abs() <= tolerance,
            "scroll input cannot reach the last row: {self:?}, max_offset={max_offset}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gutter_layout(reserved: f32, scale: f32) -> ScrollGutter {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(scale);
        let mut measured = None;
        for _ in 0..4 {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400.0, 200.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    let scroll = &mut ui.spacing_mut().scroll;
                    scroll.floating = true;
                    scroll.bar_width = 10.0;
                    scroll.bar_inner_margin = 4.0;
                    scroll.floating_allocated_width = reserved;
                    let output = egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for _ in 0..30 {
                                ui.allocate_exact_size(
                                    egui::vec2(ui.available_width(), 24.0),
                                    egui::Sense::hover(),
                                );
                            }
                            ui.max_rect().union(ui.min_rect())
                        });
                    measured = Some(ScrollGutter::from_output(ui.ctx(), &output));
                },
            )
            .drop_without_applying_deltas();
        }
        measured.unwrap()
    }

    #[test]
    fn scroll_content_gutter_accepts_reserved_floating_bar_at_both_scales() {
        let scroll = egui::style::ScrollStyle {
            floating_allocated_width: 14.0,
            bar_inner_margin: 4.0,
            bar_width: 10.0,
            ..Default::default()
        };
        ScrollGutter::assert_reserved_width(&scroll);
        for scale in [1.0, 2.0] {
            gutter_layout(14.0, scale).assert_no_overlap(scale);
        }
    }

    #[test]
    #[should_panic(expected = "floating scrollbar reservation must include")]
    fn scroll_content_gutter_detects_missing_inner_margin_reservation() {
        ScrollGutter::assert_reserved_width(&egui::style::ScrollStyle {
            floating_allocated_width: 10.0,
            bar_inner_margin: 4.0,
            bar_width: 10.0,
            ..Default::default()
        });
    }

    #[test]
    #[should_panic(expected = "content overlaps vertical scrollbar")]
    fn scroll_content_gutter_detects_unreserved_floating_bar() {
        gutter_layout(0.0, 1.0).assert_no_overlap(1.0);
    }

    // Positive/negative controls use real egui allocation, including the spacing
    // that caused the fullscreen HUD regression. No snapshot baseline can mask it.
    fn row_layout(spacing: f32, height: f32) -> ScrollLayout {
        let ctx = egui::Context::default();
        let mut measured = None;
        for _ in 0..3 {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400.0, height),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = spacing;
                            let output = egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    for _ in 0..5 {
                                        ui.allocate_exact_size(
                                            egui::vec2(300.0, 48.0),
                                            egui::Sense::hover(),
                                        );
                                    }
                                });
                            measured = Some(ScrollLayout::from_output(&output));
                        });
                },
            )
            .drop_without_applying_deltas();
        }
        measured.unwrap()
    }

    #[test]
    fn calculated_scroll_height_accepts_matching_rows() {
        row_layout(0.0, 240.0).assert_height(
            HeightExpectation::Fits,
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 240.0)),
            1.0,
        );
    }

    #[test]
    #[should_panic(expected = "unnecessary vertical scrolling")]
    fn calculated_scroll_height_rejects_unaccounted_item_spacing() {
        row_layout(3.0, 240.0).assert_height(
            HeightExpectation::Fits,
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 240.0)),
            1.0,
        );
    }
}
