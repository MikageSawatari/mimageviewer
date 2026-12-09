//! Physical client-pixel damage and offscreen composition for capture overlays.
//! The white FrameRect is one pixel *inside* the clipped selection rectangle.
use super::capture_pixels::CaptureRect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PixelRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
impl PixelRect {
    pub fn width(self) -> i32 {
        self.right - self.left
    }
    pub fn height(self) -> i32 {
        self.bottom - self.top
    }
    fn intersection(self, other: Self) -> Option<Self> {
        let rect = Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        (rect.left < rect.right && rect.top < rect.bottom).then_some(rect)
    }
    fn translated(self, x: i32, y: i32) -> Self {
        Self {
            left: self.left + x,
            top: self.top + y,
            right: self.right + x,
            bottom: self.bottom + y,
        }
    }
}

fn client_selection(window: CaptureRect, selection: Option<CaptureRect>) -> Option<PixelRect> {
    let rect = window.intersection(selection?)?;
    let left = (i64::from(rect.x) - i64::from(window.x)) as i32;
    let top = (i64::from(rect.y) - i64::from(window.y)) as i32;
    Some(PixelRect {
        left,
        top,
        right: left + rect.width as i32,
        bottom: top + rect.height as i32,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Appearance {
    Dark,
    Image,
    Frame,
}
fn appearance(rect: Option<PixelRect>, x: i32, y: i32) -> Appearance {
    let Some(rect) = rect.filter(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
    else {
        return Appearance::Dark;
    };
    if x == rect.left || x == rect.right - 1 || y == rect.top || y == rect.bottom - 1 {
        Appearance::Frame
    } else {
        Appearance::Image
    }
}

/// Exact differences of the three paint classes, including the one-pixel frame.
/// Partition at selection/frame edges (at most eight coordinates per axis), not
/// at every screen pixel. Merge matching row spans into disjoint rectangles.
pub(super) fn selection_damage(
    window: CaptureRect,
    old: Option<CaptureRect>,
    new: Option<CaptureRect>,
) -> Vec<PixelRect> {
    let old = client_selection(window, old);
    let new = client_selection(window, new);
    if old == new {
        return Vec::new();
    }
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for rect in [old, new].into_iter().flatten() {
        xs.extend([rect.left, rect.left + 1, rect.right - 1, rect.right]);
        ys.extend([rect.top, rect.top + 1, rect.bottom - 1, rect.bottom]);
    }
    xs.sort_unstable();
    xs.dedup();
    ys.sort_unstable();
    ys.dedup();
    let mut damage: Vec<PixelRect> = Vec::new();
    for y in ys.windows(2) {
        let mut rows: Vec<PixelRect> = Vec::new();
        for x in xs.windows(2) {
            if appearance(old, x[0], y[0]) == appearance(new, x[0], y[0]) {
                continue;
            }
            if let Some(last) = rows.last_mut().filter(|last| last.right == x[0]) {
                last.right = x[1];
            } else {
                rows.push(PixelRect {
                    left: x[0],
                    top: y[0],
                    right: x[1],
                    bottom: y[1],
                });
            }
        }
        for row in rows {
            if let Some(last) = damage.iter_mut().find(|last| {
                last.left == row.left && last.right == row.right && last.bottom == row.top
            }) {
                last.bottom = row.bottom;
            } else {
                damage.push(row);
            }
        }
    }
    damage
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Buffer,
    Window,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PaintOp {
    Clear,
    Darken {
        source: PixelRect,
    },
    Selection {
        source: PixelRect,
        destination: PixelRect,
    },
    Outline {
        rect: PixelRect,
    },
    Present {
        destination: PixelRect,
    },
}
impl PaintOp {
    pub fn target(self) -> Target {
        match self {
            Self::Present { .. } => Target::Window,
            _ => Target::Buffer,
        }
    }
}

pub(super) struct PaintPlan {
    pub area: PixelRect,
    selection: Option<PixelRect>,
}
impl PaintPlan {
    /// Empty paints allocate nothing. All offsets are client pixels, including
    /// non-zero rcPaint origins on negative-coordinate/high-DPI monitors.
    pub fn new(
        window: CaptureRect,
        selection: Option<CaptureRect>,
        paint: PixelRect,
    ) -> Option<Self> {
        let client = PixelRect {
            left: 0,
            top: 0,
            right: window.width as i32,
            bottom: window.height as i32,
        };
        Some(Self {
            area: client.intersection(paint)?,
            selection: client_selection(window, selection),
        })
    }
    pub fn buffer_rect(&self) -> PixelRect {
        PixelRect {
            left: 0,
            top: 0,
            right: self.area.width(),
            bottom: self.area.height(),
        }
    }
    pub fn operations(&self) -> Vec<PaintOp> {
        let mut ops = vec![PaintOp::Clear, PaintOp::Darken { source: self.area }];
        if let Some(selection) = self
            .selection
            .filter(|selection| selection.intersection(self.area).is_some())
        {
            let source = selection.intersection(self.area).unwrap();
            ops.push(PaintOp::Selection {
                source,
                destination: source.translated(-self.area.left, -self.area.top),
            });
            // Keep the original outline. Clipping it to rcPaint *before*
            // FrameRect would invent white borders at the damage boundary.
            if source.left == selection.left
                || source.right == selection.right
                || source.top == selection.top
                || source.bottom == selection.bottom
            {
                ops.push(PaintOp::Outline {
                    rect: selection.translated(-self.area.left, -self.area.top),
                });
            }
        }
        ops.push(PaintOp::Present {
            destination: self.area,
        });
        ops
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn capture(x: i32, y: i32, width: u32, height: u32) -> CaptureRect {
        CaptureRect {
            x,
            y,
            width,
            height,
        }
    }
    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> PixelRect {
        PixelRect {
            left,
            top,
            right,
            bottom,
        }
    }
    fn check_damage(window: CaptureRect, old: Option<CaptureRect>, new: Option<CaptureRect>) {
        let damage = selection_damage(window, old, new);
        // Independent pixel oracle for small test monitors. Covers frame pixels
        // that become image interior even when both selections contain them.
        let classify = |selection: Option<CaptureRect>, x: i32, y: i32| {
            let Some(s) = selection.and_then(|selection| window.intersection(selection)) else {
                return 0;
            };
            let x = x + window.x;
            let y = y + window.y;
            if x < s.x || i64::from(x) >= s.right() || y < s.y || i64::from(y) >= s.bottom() {
                0
            } else if x == s.x
                || i64::from(x) == s.right() - 1
                || y == s.y
                || i64::from(y) == s.bottom() - 1
            {
                2
            } else {
                1
            }
        };
        for changed in &damage {
            assert!(changed.left >= 0 && changed.top >= 0);
            assert!(changed.right <= window.width as i32 && changed.bottom <= window.height as i32);
            assert!(changed.width() > 0 && changed.height() > 0);
        }
        for y in 0..window.height as i32 {
            for x in 0..window.width as i32 {
                let count = damage
                    .iter()
                    .filter(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
                    .count();
                assert_eq!(
                    count,
                    usize::from(classify(old, x, y) != classify(new, x, y)),
                    "pixel ({x},{y})"
                );
            }
        }
    }
    #[test]
    fn damage_covers_appearance_growth_shrink_move_and_removal_without_unchanged_pixels() {
        let window = capture(0, 0, 30, 25);
        let a = Some(capture(3, 4, 12, 10));
        let larger = Some(capture(3, 4, 18, 16));
        let moved = Some(capture(9, 8, 12, 10));
        for (old, new) in [
            (None, a),
            (a, larger),
            (larger, a),
            (a, moved),
            (a, Some(capture(22, 4, 6, 10))),
            (a, None),
            (a, a),
        ] {
            check_damage(window, old, new);
        }
        assert!(selection_damage(window, a, a).is_empty());
        assert_eq!(selection_damage(window, None, a), vec![rect(3, 4, 15, 14)]);
    }
    #[test]
    fn damage_skips_untouched_monitors_and_handles_negative_origins_and_clipped_edges() {
        let window = capture(-30, -20, 30, 25);
        let outside = Some(capture(1, 1, 10, 10));
        assert!(selection_damage(window, None, outside).is_empty());
        assert!(selection_damage(window, outside, Some(capture(50, 50, 5, 5))).is_empty());
        assert!(
            selection_damage(
                window,
                Some(capture(-35, -25, 40, 40)),
                Some(capture(-40, -30, 50, 50))
            )
            .is_empty()
        );
        for (old, new) in [
            (None, Some(capture(-35, -22, 15, 10))),
            (
                Some(capture(-30, -20, 12, 12)),
                Some(capture(-30, -20, 13, 13)),
            ),
            (Some(capture(-2, 1, 2, 4)), None),
        ] {
            check_damage(window, old, new);
        }
    }
    #[test]
    fn damage_includes_old_frame_becoming_interior_and_one_pixel_selection_edges() {
        let window = capture(0, 0, 12, 12);
        let old = Some(capture(2, 2, 5, 5));
        let new = Some(capture(1, 1, 7, 7));
        check_damage(window, old, new);
        let damage = selection_damage(window, old, new);
        assert!(
            damage
                .iter()
                .any(|r| r.left <= 2 && r.right > 2 && r.top <= 4 && r.bottom > 4)
        );
        for (old, new) in [
            (None, Some(capture(11, 0, 1, 12))),
            (Some(capture(0, 0, 1, 1)), Some(capture(0, 0, 2, 2))),
            (Some(capture(1, 1, 2, 8)), Some(capture(1, 1, 3, 8))),
        ] {
            check_damage(window, old, new);
        }
    }
    #[test]
    fn paint_composes_offscreen_and_presents_once_for_initial_and_partial_paints() {
        let window = capture(-3840, 0, 3840, 2160);
        for (paint, selection) in [
            (rect(0, 0, 3840, 2160), None),
            (rect(20, 30, 80, 90), Some(capture(-3830, 10, 100, 100))),
        ] {
            let plan = PaintPlan::new(window, selection, paint).unwrap();
            assert_eq!(
                plan.buffer_rect(),
                rect(0, 0, paint.width(), paint.height())
            );
            let ops = plan.operations();
            assert_eq!(ops.first(), Some(&PaintOp::Clear));
            assert_eq!(ops.last(), Some(&PaintOp::Present { destination: paint }));
            assert_eq!(
                ops.iter()
                    .filter(|op| op.target() == Target::Window)
                    .count(),
                1
            );
            assert!(
                ops[..ops.len() - 1]
                    .iter()
                    .all(|op| op.target() == Target::Buffer)
            );
        }
    }
    #[test]
    fn partial_paint_uses_source_offset_and_original_outline_without_a_false_clip_border() {
        let plan = PaintPlan::new(
            capture(-100, -200, 100, 100),
            Some(capture(-90, -180, 60, 60)),
            rect(10, 40, 50, 60),
        )
        .unwrap();
        assert_eq!(
            plan.operations(),
            vec![
                PaintOp::Clear,
                PaintOp::Darken {
                    source: rect(10, 40, 50, 60)
                },
                PaintOp::Selection {
                    source: rect(10, 40, 50, 60),
                    destination: rect(0, 0, 40, 20)
                },
                PaintOp::Outline {
                    rect: rect(0, -20, 60, 40)
                },
                PaintOp::Present {
                    destination: rect(10, 40, 50, 60)
                }
            ]
        );
        assert!(PaintPlan::new(capture(0, 0, 100, 100), None, rect(20, 20, 20, 30)).is_none());
        assert!(PaintPlan::new(capture(0, 0, 100, 100), None, rect(100, 0, 110, 20)).is_none());
    }

    #[test]
    fn physical_landscape_portrait_monitor_sizes_and_partial_buffer_sizes_are_preserved() {
        for window in [
            capture(-3840, 0, 3840, 2160),
            capture(0, -100, 2160, 3840),
            capture(2160, 0, 1920, 1200),
        ] {
            let full = PaintPlan::new(
                window,
                None,
                rect(0, 0, window.width as i32, window.height as i32),
            )
            .unwrap();
            assert_eq!(full.buffer_rect().width(), window.width as i32);
            assert_eq!(full.buffer_rect().height(), window.height as i32);
            let partial = PaintPlan::new(window, None, rect(40, 70, 120, 210)).unwrap();
            assert_eq!(partial.buffer_rect(), rect(0, 0, 80, 140));
            assert_eq!(
                partial.operations()[1],
                PaintOp::Darken {
                    source: rect(40, 70, 120, 210)
                }
            );
        }
    }
}
