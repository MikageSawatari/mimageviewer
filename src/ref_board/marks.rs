//! Source-image annotations and shared, native-free input/drawing geometry.
use super::{
    board_state::CaptureToken,
    geometry::{GripMetrics, ImageSize, Point, Rect},
    model::NormRect,
    render_plan::RenderPlan,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MarkColor(pub u32);
pub(crate) const LEGACY_COLOR: MarkColor = MarkColor(0xE5262E);
pub(crate) const LEGACY_WIDTH: f32 = 3.0;
pub(crate) const COLORS: [(MarkColor, &str); 6] = [
    (LEGACY_COLOR, "赤"),
    (MarkColor(0x1E6FE0), "青"),
    (MarkColor(0x1FA33A), "緑"),
    (MarkColor(0xF5C400), "黄"),
    (MarkColor(0xFFFFFF), "白"),
    (MarkColor(0x1A1A1A), "黒"),
];
pub(crate) const WIDTHS: [(f32, &str); 3] = [(2.0, "細い"), (3.0, "ふつう"), (5.0, "太い")];
pub(crate) const TEXT_SIZES: [(f32, &str); 3] = [(12.0, "小"), (16.0, "中"), (24.0, "大")];
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MarkStyle {
    pub color: MarkColor,
    pub width: f32,
    pub text_size: f32,
}
impl Default for MarkStyle {
    fn default() -> Self {
        Self {
            color: COLORS[0].0,
            width: WIDTHS[1].0,
            text_size: TEXT_SIZES[1].0,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MarkStyleChoice {
    Color(usize),
    Width(usize),
    TextSize(usize),
}
pub(crate) fn halo_for(color: MarkColor) -> MarkColor {
    let linear = |shift: u32| {
        let c = ((color.0 >> shift) & 255) as f64 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    if 0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0) > 0.5 {
        MarkColor(0x1A1A1A)
    } else {
        MarkColor(0xFFFFFF)
    }
}
pub(crate) const LIMIT: usize = 300;
pub(crate) const TEXT_LIMIT: usize = 100;
// Eraser boundaries in physical client pixels, independent of DPI. Distances
// within this allowance belong to an inclusive hit boundary; ink must cross its
// boundary by more than this allowance. Do not apply to normalized source data.
const BOUNDARY_EPS: f64 = 1e-6;

fn boundary_includes(value: f64, limit: f64) -> bool {
    value <= limit + BOUNDARY_EPS
}
fn boundary_crossed(value: f64, limit: f64) -> bool {
    value < limit - BOUNDARY_EPS
}
fn contains_hit(rect: Rect, point: Point) -> bool {
    boundary_includes(rect.x, point.x)
        && boundary_includes(rect.y, point.y)
        && boundary_includes(point.x, rect.x + rect.width)
        && boundary_includes(point.y, rect.y + rect.height)
}
fn strictly_contains_hit(rect: Rect, point: Point) -> bool {
    boundary_crossed(rect.x, point.x)
        && boundary_crossed(rect.y, point.y)
        && boundary_crossed(point.x, rect.x + rect.width)
        && boundary_crossed(point.y, rect.y + rect.height)
}
fn ink_overlaps(a: Rect, b: Rect) -> bool {
    boundary_crossed(a.x, b.x + b.width)
        && boundary_crossed(b.x, a.x + a.width)
        && boundary_crossed(a.y, b.y + b.height)
        && boundary_crossed(b.y, a.y + a.height)
}
pub(crate) type NormPoint = Point;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Mark {
    Ellipse {
        rect: NormRect,
        color: MarkColor,
        width: f32,
    },
    Box {
        rect: NormRect,
        color: MarkColor,
        width: f32,
    },
    Text {
        at: NormPoint,
        size: f32,
        text: String,
        color: MarkColor,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tool {
    Ellipse,
    Box,
    Text,
    Eraser,
}
pub(crate) const TOOLS: [Tool; 4] = [Tool::Ellipse, Tool::Box, Tool::Text, Tool::Eraser];
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MarkDrag {
    pub token: CaptureToken,
    pub anchor: NormPoint,
    pub current: NormPoint,
    pub physical_anchor: Point,
    pub physical_current: Point,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ToolbarView {
    pub selected: Option<Tool>,
    pub style: MarkStyle,
    pub style_open: bool,
}

pub(crate) fn valid_text(text: &str) -> bool {
    !text.is_empty()
        && !text.contains(['\r', '\n', '\0'])
        && text.encode_utf16().count() <= TEXT_LIMIT
}
pub(crate) fn valid(mark: &Mark) -> bool {
    match mark {
        Mark::Ellipse { rect, color, width } | Mark::Box { rect, color, width } => {
            rect.is_valid()
                && color.0 <= 0xFFFFFF
                && width.is_finite()
                && (1.0..=12.0).contains(width)
        }
        Mark::Text {
            at,
            size,
            text,
            color,
        } => {
            color.0 <= 0xFFFFFF
                && at.x.is_finite()
                && at.y.is_finite()
                && (0.0..=1.0).contains(&at.x)
                && (0.0..=1.0).contains(&at.y)
                && size.is_finite()
                && *size > 0.0
                && valid_text(text)
        }
    }
}
pub(crate) fn to_json(marks: &[Mark]) -> Result<String, &'static str> {
    if marks.len() > LIMIT || !marks.iter().all(valid) {
        return Err("invalid marks");
    }
    if marks.is_empty() {
        return Ok(String::new());
    }
    let values: Vec<_> = marks
        .iter()
        .map(|mark| match mark {
            Mark::Ellipse { rect, color, width } | Mark::Box { rect, color, width } => {
                serde_json::json!({
                    "k": if matches!(mark, Mark::Ellipse { .. }) { "e" } else { "r" },
                    "c": format!("#{:06X}", color.0), "w": width,
                    "l": rect.left, "t": rect.top, "r": rect.right, "b": rect.bottom,
                })
            }
            Mark::Text {
                at,
                size,
                text,
                color,
            } => serde_json::json!({
                "c": format!("#{:06X}", color.0),
                "k": "t", "x": at.x, "y": at.y, "s": size, "text": text,
            }),
        })
        .collect();
    serde_json::to_string(&serde_json::json!({"v": 1, "m": values})).map_err(|_| "invalid marks")
}
pub(crate) fn from_json(text: &str) -> Result<Vec<Mark>, &'static str> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let value: serde_json::Value = serde_json::from_str(text).map_err(|_| "invalid marks JSON")?;
    if value["v"].as_u64() != Some(1) {
        return Err("unsupported marks version");
    }
    let values = value["m"].as_array().ok_or("invalid marks list")?;
    if values.len() > LIMIT {
        return Err("too many marks");
    }
    values
        .iter()
        .map(|v| {
            let number = |key: &str| v[key].as_f64().ok_or("invalid mark number");
            let color = match v.get("c") {
                None => LEGACY_COLOR,
                Some(value) => {
                    let s = value.as_str().ok_or("invalid mark color")?;
                    if s.len() != 7
                        || !s.starts_with('#')
                        || !s.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
                    {
                        return Err("invalid mark color");
                    }
                    MarkColor(u32::from_str_radix(&s[1..], 16).map_err(|_| "invalid mark color")?)
                }
            };
            let mark = match v["k"].as_str() {
                Some(k @ ("e" | "r")) => {
                    let rect = NormRect {
                        left: number("l")?,
                        top: number("t")?,
                        right: number("r")?,
                        bottom: number("b")?,
                    };
                    let width = match v.get("w") {
                        None => LEGACY_WIDTH,
                        Some(value) => {
                            let n = value.as_f64().ok_or("invalid mark width")?;
                            if !n.is_finite() || !(1.0..=12.0).contains(&n) {
                                return Err("invalid mark width");
                            }
                            n as f32
                        }
                    };
                    if k == "e" {
                        Mark::Ellipse { rect, color, width }
                    } else {
                        Mark::Box { rect, color, width }
                    }
                }
                Some("t") => Mark::Text {
                    at: Point {
                        x: number("x")?,
                        y: number("y")?,
                    },
                    color,
                    size: number("s")? as f32,
                    text: v["text"].as_str().ok_or("invalid mark text")?.to_owned(),
                },
                _ => return Err("unknown mark kind"),
            };
            if valid(&mark) {
                Ok(mark)
            } else {
                Err("invalid mark value")
            }
        })
        .collect()
}

/// Client physical pixels. Unlike source_point, normal cropped views are valid.
pub(crate) fn to_client(plan: &RenderPlan, p: NormPoint) -> Point {
    plan.transform.map(Point {
        x: (p.x - plan.source.left) / (plan.source.right - plan.source.left),
        y: (p.y - plan.source.top) / (plan.source.bottom - plan.source.top),
    })
}
pub(crate) fn from_client(plan: &RenderPlan, p: Point) -> NormPoint {
    let t = plan.transform;
    let determinant = t.m11 * t.m22 - t.m12 * t.m21;
    let x = p.x - t.dx;
    let y = p.y - t.dy;
    Point {
        x: plan.source.left
            + (x * t.m22 - y * t.m21) / determinant * (plan.source.right - plan.source.left),
        y: plan.source.top
            + (y * t.m11 - x * t.m12) / determinant * (plan.source.bottom - plan.source.top),
    }
}
pub(crate) fn client_rect(plan: &RenderPlan, rect: NormRect) -> Rect {
    let a = to_client(
        plan,
        Point {
            x: rect.left,
            y: rect.top,
        },
    );
    let b = to_client(
        plan,
        Point {
            x: rect.right,
            y: rect.bottom,
        },
    );
    Rect {
        x: a.x.min(b.x),
        y: a.y.min(b.y),
        width: (b.x - a.x).abs(),
        height: (b.y - a.y).abs(),
    }
}
/// Physical lengths of each unrotated normalized source axis.
pub(crate) fn axis_lengths(plan: &RenderPlan) -> Point {
    let t = plan.transform;
    Point {
        x: t.m11.hypot(t.m12) / (plan.source.right - plan.source.left),
        y: t.m21.hypot(t.m22) / (plan.source.bottom - plan.source.top),
    }
}
pub(crate) fn image_scale(plan: &RenderPlan, size: ImageSize) -> f64 {
    axis_lengths(plan).y / f64::from(size.height)
}

#[cfg(test)]
mod review_tests {
    use super::*;
    use crate::ref_board::{
        model::{ItemView, Rotation90},
        render_plan::render_plan,
    };
    fn make(plan: &RenderPlan, a: Point, b: Point, physical: Option<(Point, Point)>) -> Mark {
        let (physical_anchor, physical_current) =
            physical.unwrap_or((to_client(plan, a), to_client(plan, b)));
        shape(
            Tool::Box,
            MarkDrag {
                token: CaptureToken(1),
                anchor: a,
                current: b,
                physical_anchor,
                physical_current,
            },
            plan,
            ImageSize {
                width: 800,
                height: 600,
            },
            96,
            MarkStyle::default(),
        )
    }
    #[test]
    fn fractional_crop_full_and_outside_drags_and_oversized_click_never_invert_clamp() {
        for high in [1.0, 0.7] {
            let crop = NormRect {
                left: 0.1,
                top: 0.1,
                right: high,
                bottom: high,
            };
            for extent in [1, 100] {
                let plan = render_plan(
                    &ItemView {
                        crop,
                        ..ItemView::default()
                    },
                    None,
                    extent,
                    extent,
                )
                .unwrap();
                for (a, b) in [
                    (Point { x: 0.1, y: 0.1 }, Point { x: high, y: high }),
                    (Point { x: 0.1, y: 0.1 }, Point { x: 2.0, y: 2.0 }),
                    (Point { x: 0.3, y: 0.3 }, Point { x: 0.3, y: 0.3 }),
                ] {
                    let mark = make(&plan, a, b, None);
                    assert!(valid(&mark));
                    if extent == 1 {
                        assert_eq!(
                            mark,
                            Mark::Box {
                                rect: crop,
                                color: crate::ref_board::marks::LEGACY_COLOR,
                                width: crate::ref_board::marks::LEGACY_WIDTH
                            }
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn outside_endpoints_preserve_anchor_edges_for_rotations_and_flips() {
        for rotation in [
            Rotation90::Deg0,
            Rotation90::Deg90,
            Rotation90::Deg180,
            Rotation90::Deg270,
        ] {
            for flip_h in [false, true] {
                for flip_v in [false, true] {
                    let plan = render_plan(
                        &ItemView {
                            rotation,
                            flip_h,
                            flip_v,
                            ..ItemView::default()
                        },
                        None,
                        400,
                        300,
                    )
                    .unwrap();
                    for (a, b, expected) in [
                        (
                            Point { x: 0.7, y: 0.3 },
                            Point { x: 1.3, y: 0.8 },
                            NormRect {
                                left: 0.7,
                                top: 0.3,
                                right: 1.0,
                                bottom: 0.8,
                            },
                        ),
                        (
                            Point { x: 0.3, y: 0.8 },
                            Point { x: -0.3, y: 0.2 },
                            NormRect {
                                left: 0.0,
                                top: 0.2,
                                right: 0.3,
                                bottom: 0.8,
                            },
                        ),
                        (
                            Point { x: 0.3, y: 0.7 },
                            Point { x: 0.8, y: 1.3 },
                            NormRect {
                                left: 0.3,
                                top: 0.7,
                                right: 0.8,
                                bottom: 1.0,
                            },
                        ),
                        (
                            Point { x: 0.8, y: 0.3 },
                            Point { x: 0.2, y: -0.3 },
                            NormRect {
                                left: 0.2,
                                top: 0.0,
                                right: 0.8,
                                bottom: 0.3,
                            },
                        ),
                    ] {
                        let Mark::Box { rect, .. } = make(&plan, a, b, None) else {
                            unreachable!()
                        };
                        for (x, y) in [
                            (rect.left, expected.left),
                            (rect.top, expected.top),
                            (rect.right, expected.right),
                            (rect.bottom, expected.bottom),
                        ] {
                            assert!((x - y).abs() < 1e-12);
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn click_boundary_uses_physical_deltas_at_different_origins() {
        for (width, origins) in [(713, [13.0, 317.0]), (400, [112.0, 317.0])] {
            let plan = render_plan(&ItemView::default(), None, width, 997).unwrap();
            for origin in origins {
                for delta in [3.0, 4.0, 5.0] {
                    let a = Point {
                        x: origin,
                        y: 100.0,
                    };
                    let b = Point {
                        x: origin + delta,
                        y: 100.0,
                    };
                    let Mark::Box { rect, .. } = make(
                        &plan,
                        from_client(&plan, a),
                        from_client(&plan, b),
                        Some((a, b)),
                    ) else {
                        unreachable!()
                    };
                    assert!(
                        (client_rect(&plan, rect).width - if delta < 4.0 { 28.0 } else { delta })
                            .abs()
                            < 1e-9
                    );
                }
            }
        }
    }
    #[test]
    fn integer_drag_ellipse_center_roundtrip_stays_outside_eraser_tolerance() {
        let plan = render_plan(&ItemView::default(), None, 100, 100).unwrap();
        let a = Point { x: 25.0, y: 14.0 };
        let b = Point { x: 75.0, y: 32.0 };
        let Mark::Ellipse { rect, .. } = shape(
            Tool::Ellipse,
            MarkDrag {
                token: CaptureToken(1),
                anchor: from_client(&plan, a),
                current: from_client(&plan, b),
                physical_anchor: a,
                physical_current: b,
            },
            &plan,
            ImageSize {
                width: 100,
                height: 100,
            },
            96,
            MarkStyle::default(),
        ) else {
            unreachable!()
        };
        let rect = client_rect(&plan, rect);
        let drawn = DrawnMarks {
            revision: 7,
            dpi: 96,
            clip: Rect {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
            },
            shapes: vec![DrawnMark {
                index: 0,
                shape: DrawnShape::Ellipse(rect, 3.0),
            }],
        };
        for point in [
            Point { x: 50.0, y: 23.0 },
            Point {
                x: 50.0 + 1e-14,
                y: 23.0 + 1.78e-15,
            },
        ] {
            assert!((ellipse_distance(rect, point) - 9.0).abs() < 1e-10);
            assert_eq!(drawn.hit_revision(7, point), None);
        }
        assert_eq!(drawn.hit_revision(7, Point { x: 50.0, y: 15.0 }), Some(0));
    }
    #[test]
    fn degenerate_ellipse_distance_is_distance_to_segment_or_point() {
        for (rect, point, expected) in [
            (
                Rect {
                    x: 2.0,
                    y: 3.0,
                    width: 0.0,
                    height: 0.0,
                },
                Point { x: 5.0, y: 7.0 },
                5.0,
            ),
            (
                Rect {
                    x: 2.0,
                    y: 3.0,
                    width: 10.0,
                    height: 0.0,
                },
                Point { x: 7.0, y: 7.0 },
                4.0,
            ),
            (
                Rect {
                    x: 2.0,
                    y: 3.0,
                    width: 10.0,
                    height: 0.0,
                },
                Point { x: 15.0, y: 7.0 },
                5.0,
            ),
            (
                Rect {
                    x: 2.0,
                    y: 3.0,
                    width: 0.0,
                    height: 10.0,
                },
                Point { x: 6.0, y: 8.0 },
                4.0,
            ),
            (
                Rect {
                    x: 2.0,
                    y: 3.0,
                    width: 0.0,
                    height: 10.0,
                },
                Point { x: 5.0, y: 17.0 },
                5.0,
            ),
        ] {
            let distance = ellipse_distance(rect, point);
            assert!(distance.is_finite());
            assert!((distance - expected).abs() < 1e-12);
        }
        let rect = Rect {
            x: 25.0,
            y: 14.0,
            width: 50.0,
            height: 18.0,
        };
        for offset in [0.0, 1.78e-15, 1e-12] {
            assert!(
                (ellipse_distance(
                    rect,
                    Point {
                        x: 50.0 + offset,
                        y: 23.0 + offset
                    }
                ) - 9.0)
                    .abs()
                    < 1e-10
            );
        }
    }
    #[test]
    fn enclosing_outline_contact_is_hidden_but_positive_clip_overlap_is_visible() {
        for delta in [0.0, -0.01, 0.01] {
            let clip = Rect {
                x: 0.0,
                y: 0.0,
                width: 128.0,
                height: 128.0,
            };
            let rect = Rect {
                x: -10.0,
                y: -10.0,
                width: 140.25 + delta,
                height: 148.0,
            };
            assert_eq!(painted_visible(rect, false, clip, 2.25), delta < 0.0);
            let drawn = DrawnMarks {
                revision: 0,
                dpi: 96,
                clip,
                shapes: vec![DrawnMark {
                    index: 0,
                    shape: DrawnShape::Box(rect, 3.0),
                }],
            };
            assert_eq!(
                drawn.hit_revision(
                    0,
                    Point {
                        x: 127.999,
                        y: 64.0
                    }
                ),
                if delta < 0.0 { Some(0) } else { None }
            );
            // The circle encloses the entire clip. Its white inner edge passes
            // exactly through (12,16) when radius = hypot(12,16) + 2.25.
            let clip = Rect {
                x: 0.0,
                y: 0.0,
                width: 12.0,
                height: 16.0,
            };
            let radius = 22.25 + delta;
            let rect = Rect {
                x: -radius,
                y: -radius,
                width: 2.0 * radius,
                height: 2.0 * radius,
            };
            assert_eq!(painted_visible(rect, true, clip, 2.25), delta < 0.0);
            let drawn = DrawnMarks {
                revision: 0,
                dpi: 96,
                clip,
                shapes: vec![DrawnMark {
                    index: 0,
                    shape: DrawnShape::Ellipse(rect, 3.0),
                }],
            };
            assert_eq!(
                drawn.hit_revision(
                    0,
                    Point {
                        x: 11.999,
                        y: 15.999
                    }
                ),
                if delta < 0.0 { Some(0) } else { None }
            );
        }
    }
    #[test]
    fn hidden_new_outline_does_not_mask_visible_old_outline() {
        for ellipse in [false, true] {
            let shape = |rect| {
                if ellipse {
                    DrawnShape::Ellipse(rect, 3.0)
                } else {
                    DrawnShape::Box(rect, 3.0)
                }
            };
            let drawn = DrawnMarks {
                revision: 0,
                dpi: 96,
                clip: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 100.0,
                    height: 100.0,
                },
                shapes: vec![
                    DrawnMark {
                        index: 0,
                        shape: shape(Rect {
                            x: -20.0,
                            y: 20.0,
                            width: 24.0,
                            height: 24.0,
                        }),
                    },
                    DrawnMark {
                        index: 1,
                        shape: shape(Rect {
                            x: -28.0,
                            y: 20.0,
                            width: 24.0,
                            height: 24.0,
                        }),
                    },
                ],
            };
            assert_eq!(drawn.hit_revision(0, Point { x: 1.0, y: 32.0 }), Some(0));
        }
    }
    #[test]
    fn thin_ellipse_distance_accepts_six_pixels_near_both_tips() {
        for vertical in [false, true] {
            for end in [false, true] {
                let mut r = Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 200.0,
                    height: 12.0,
                };
                let theta: f64 = if end { 0.2 } else { std::f64::consts::PI - 0.2 };
                let boundary = Point {
                    x: 100.0 + 100.0 * theta.cos(),
                    y: 6.0 + 6.0 * theta.sin(),
                };
                let nx = theta.cos() / 100.0;
                let ny = theta.sin() / 6.0;
                let n = nx.hypot(ny);
                for distance in [5.9, 6.1] {
                    let mut p = Point {
                        x: boundary.x + distance * nx / n,
                        y: boundary.y + distance * ny / n,
                    };
                    if vertical {
                        std::mem::swap(&mut p.x, &mut p.y);
                    }
                    if vertical {
                        r = Rect {
                            x: 0.0,
                            y: 0.0,
                            width: 12.0,
                            height: 200.0,
                        };
                    }
                    let drawn = DrawnMarks {
                        revision: 0,
                        dpi: 96,
                        clip: Rect {
                            x: -20.0,
                            y: -20.0,
                            width: 250.0,
                            height: 250.0,
                        },
                        shapes: vec![DrawnMark {
                            index: 0,
                            shape: DrawnShape::Ellipse(r, 3.0),
                        }],
                    };
                    assert_eq!(
                        drawn.hit_revision(0, p),
                        if distance < 6.0 { Some(0) } else { None }
                    );
                }
            }
        }
    }

    #[test]
    fn noncircular_ellipse_clip_contact_uses_shared_physical_boundary_allowance() {
        let clip = Rect {
            x: 0.0,
            y: 0.0,
            width: 304.0,
            height: 126.0,
        };
        let corner = Point { x: 304.0, y: 126.0 };
        let original = Rect {
            x: -40.25,
            y: -45.0,
            width: 384.0,
            height: 216.0,
        };
        assert!((ellipse_distance(original, corner) - 2.25).abs() < BOUNDARY_EPS);
        for offset in [0.0, -0.01, 0.01] {
            // Scaling around the contact corner scales its distance to the
            // ellipse too, without changing the 96-DPI white stroke half-width.
            let scale = (2.25 + offset) / 2.25;
            let rect = Rect {
                x: corner.x + (original.x - corner.x) * scale,
                y: corner.y + (original.y - corner.y) * scale,
                width: original.width * scale,
                height: original.height * scale,
            };
            let drawn = DrawnMarks {
                revision: 3,
                dpi: 96,
                clip,
                shapes: vec![DrawnMark {
                    index: 0,
                    shape: DrawnShape::Ellipse(rect, 3.0),
                }],
            };
            assert_eq!(
                drawn.hit_revision(3, Point { x: 303.0, y: 125.0 }),
                if offset < 0.0 { Some(0) } else { None }
            );
        }
    }

    #[test]
    fn minor_axis_six_pixel_boundary_hits_in_both_orientations() {
        for vertical in [false, true] {
            let rect = if vertical {
                Rect {
                    x: 118.0,
                    y: 96.0,
                    width: 20.0,
                    height: 64.0,
                }
            } else {
                Rect {
                    x: 96.0,
                    y: 118.0,
                    width: 64.0,
                    height: 20.0,
                }
            };
            let drawn = DrawnMarks {
                revision: 0,
                dpi: 96,
                clip: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 300.0,
                    height: 300.0,
                },
                shapes: vec![DrawnMark {
                    index: 0,
                    shape: DrawnShape::Ellipse(rect, 3.0),
                }],
            };
            for sign in [-1.0, 1.0] {
                for excess in [0.0, 0.25 * BOUNDARY_EPS, 0.01] {
                    let coordinate = 128.0 + sign * (10.0 + 6.0 + excess);
                    let point = if vertical {
                        Point {
                            x: coordinate,
                            y: 128.0,
                        }
                    } else {
                        Point {
                            x: 128.0,
                            y: coordinate,
                        }
                    };
                    assert_eq!(
                        drawn.hit_revision(0, point),
                        if excess <= BOUNDARY_EPS {
                            Some(0)
                        } else {
                            None
                        }
                    );
                }
            }
        }
    }

    #[test]
    fn eraser_box_inner_outer_and_small_boundaries_share_the_allowance() {
        let clip = Rect {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 300.0,
        };
        let drawn = DrawnMarks {
            revision: 0,
            dpi: 96,
            clip,
            shapes: vec![DrawnMark {
                index: 0,
                shape: DrawnShape::Box(
                    Rect {
                        x: 20.0,
                        y: 20.0,
                        width: 100.0,
                        height: 100.0,
                    },
                    3.0,
                ),
            }],
        };
        for edge in [20.0, 120.0] {
            for direction in [-1.0, 1.0] {
                for excess in [0.0, 0.25 * BOUNDARY_EPS, 0.01] {
                    let coordinate = edge + direction * (6.0 + excess);
                    for point in [
                        Point {
                            x: coordinate,
                            y: 70.0,
                        },
                        Point {
                            x: 70.0,
                            y: coordinate,
                        },
                    ] {
                        assert_eq!(
                            drawn.hit_revision(0, point),
                            if excess <= BOUNDARY_EPS {
                                Some(0)
                            } else {
                                None
                            }
                        );
                    }
                }
            }
        }
        for ellipse in [false, true] {
            for offset in [0.0, -0.25 * BOUNDARY_EPS, -0.01] {
                let rect = Rect {
                    x: 20.0,
                    y: 20.0,
                    width: 40.0 + offset,
                    height: 40.0 + offset,
                };
                let drawn = DrawnMarks {
                    revision: 0,
                    dpi: 96,
                    clip,
                    shapes: vec![DrawnMark {
                        index: 0,
                        shape: if ellipse {
                            DrawnShape::Ellipse(rect, 3.0)
                        } else {
                            DrawnShape::Box(rect, 3.0)
                        },
                    }],
                };
                assert_eq!(
                    drawn.hit_revision(0, Point { x: 40.0, y: 40.0 }),
                    if offset < -BOUNDARY_EPS {
                        Some(0)
                    } else {
                        None
                    }
                );
            }
        }
    }

    #[test]
    fn ink_clip_overlap_requires_more_than_the_allowance_for_box_and_circle() {
        for offset in [0.0, -0.25 * BOUNDARY_EPS, -0.01, 0.01] {
            let clip = Rect {
                x: 0.0,
                y: 0.0,
                width: 128.0,
                height: 128.0,
            };
            let rect = Rect {
                x: -10.0,
                y: -10.0,
                width: 140.25 + offset,
                height: 148.0,
            };
            assert_eq!(
                painted_visible(rect, false, clip, 2.25),
                offset < -BOUNDARY_EPS
            );
            let radius = 22.25 + offset;
            let rect = Rect {
                x: -radius,
                y: -radius,
                width: radius * 2.0,
                height: radius * 2.0,
            };
            let clip = Rect {
                x: 0.0,
                y: 0.0,
                width: 12.0,
                height: 16.0,
            };
            assert_eq!(
                painted_visible(rect, true, clip, 2.25),
                offset < -BOUNDARY_EPS
            );
            // Also exercise contact with the outside of the stroke bounds.
            let outside = Rect {
                x: -20.0,
                y: 20.0,
                width: 17.75 - offset,
                height: 20.0,
            };
            assert_eq!(
                painted_visible(
                    outside,
                    false,
                    Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 100.0,
                        height: 100.0
                    },
                    2.25
                ),
                offset < -BOUNDARY_EPS
            );
        }
    }
}
pub(crate) fn shape(
    tool: Tool,
    drag: MarkDrag,
    plan: &RenderPlan,
    size: ImageSize,
    dpi: u32,
    style: MarkStyle,
) -> Mark {
    let unit = f64::from(dpi.max(1)) / 96.0;
    let lengths = axis_lengths(plan);
    let click = (drag.physical_anchor.x - drag.physical_current.x).abs() < 4.0 * unit
        && (drag.physical_anchor.y - drag.physical_current.y).abs() < 4.0 * unit;
    let axis = |a: f64, b: f64, pixels: f64, source: u32, low: f64, high: f64| {
        let b = b.clamp(low, high);
        let center = if click { a } else { (a + b) / 2.0 };
        let length = if click {
            28.0 * unit / pixels
        } else {
            (a - b)
                .abs()
                .max(4.0 * unit / pixels)
                .max(1.0 / f64::from(source))
        };
        if length >= high - low {
            return (low, high);
        }
        let start = (center - length / 2.0).clamp(low, (high - length).max(low));
        (start, (start + length).min(high))
    };
    let crop = plan.source;
    let (left, right) = axis(
        drag.anchor.x,
        drag.current.x,
        lengths.x,
        size.width,
        crop.left,
        crop.right,
    );
    let (top, bottom) = axis(
        drag.anchor.y,
        drag.current.y,
        lengths.y,
        size.height,
        crop.top,
        crop.bottom,
    );
    let rect = NormRect {
        left,
        top,
        right,
        bottom,
    };
    let MarkStyle { color, width, .. } = style;
    if tool == Tool::Ellipse {
        Mark::Ellipse { rect, color, width }
    } else {
        Mark::Box { rect, color, width }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ToolbarLayout {
    pub bounds: Rect,
    pub buttons: [Rect; 4],
    pub style_button: Option<Rect>,
    pub colors: Vec<Rect>,
    pub sizes: Vec<Rect>,
}
pub(crate) fn contains(rect: Rect, point: Point) -> bool {
    point.x >= rect.x
        && point.y >= rect.y
        && point.x < rect.x + rect.width
        && point.y < rect.y + rect.height
}
pub(crate) fn toolbar_layout(
    rect: Rect,
    dpi: u32,
    grips: GripMetrics,
    view: ToolbarView,
) -> Option<ToolbarLayout> {
    let u = f64::from(dpi.max(1)) / 96.0;
    let width = 100.0 * u; // 4*22 + 3*2 + 2*3
    let height = 28.0 * u;
    let layout = grips.layout(rect);
    let x = rect.x + (rect.width - width) / 2.0;
    let y = rect.y + layout.y.handles[0].length() + 4.0 * u;
    if x < rect.x + grips.corner.max(grips.x)
        || x + width > rect.x + rect.width - grips.corner.max(grips.x)
        || y + height + 24.0 * u > rect.y + rect.height
    {
        return None;
    }
    let expanded_x = x - 63.0 * u;
    let available = expanded_x >= rect.x + grips.corner.max(grips.x)
        && expanded_x + 226.0 * u <= rect.x + rect.width - grips.corner.max(grips.x)
        && y + 54.0 * u + 24.0 * u <= rect.y + rect.height;
    let styles = available && matches!(view.selected, Some(Tool::Ellipse | Tool::Box | Tool::Text));
    let open = styles && view.style_open;
    let cell = |i: usize, offset: f64| Rect {
        x: expanded_x + (3.0 + offset + 24.0 * i as f64) * u,
        y: y + 29.0 * u,
        width: 22.0 * u,
        height: 22.0 * u,
    };
    Some(ToolbarLayout {
        bounds: Rect {
            x: if open { expanded_x } else { x },
            y,
            width: if open {
                226.0 * u
            } else if styles {
                126.0 * u
            } else {
                width
            },
            height: if open { 54.0 * u } else { height },
        },
        style_button: styles.then_some(Rect {
            x: x + 101.0 * u,
            y: y + 3.0 * u,
            width: 22.0 * u,
            height: 22.0 * u,
        }),
        colors: if open {
            (0..6).map(|i| cell(i, 0.0)).collect()
        } else {
            Vec::new()
        },
        sizes: if open {
            (0..3).map(|i| cell(i, 150.0)).collect()
        } else {
            Vec::new()
        },
        buttons: std::array::from_fn(|i| Rect {
            x: x + (3.0 + 24.0 * i as f64) * u,
            y: y + 3.0 * u,
            width: 22.0 * u,
            height: 22.0 * u,
        }),
    })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToolbarHit {
    Tool(Tool),
    StyleButton,
    Color(usize),
    Size(usize),
    Background,
}
impl ToolbarLayout {
    pub fn hit(&self, point: Point) -> Option<ToolbarHit> {
        if !contains(self.bounds, point) {
            return None;
        }
        if let Some(tool) = self.tool_at(point) {
            return Some(ToolbarHit::Tool(tool));
        }
        if self.style_button.is_some_and(|r| contains(r, point)) {
            return Some(ToolbarHit::StyleButton);
        }
        if let Some(i) = self.colors.iter().position(|r| contains(*r, point)) {
            return Some(ToolbarHit::Color(i));
        }
        if let Some(i) = self.sizes.iter().position(|r| contains(*r, point)) {
            return Some(ToolbarHit::Size(i));
        }
        Some(ToolbarHit::Background)
    }

    pub fn tool_at(&self, point: Point) -> Option<Tool> {
        self.buttons
            .iter()
            .position(|rect| contains(*rect, point))
            .map(|i| TOOLS[i])
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum DrawnShape {
    Ellipse(Rect, f32),
    Box(Rect, f32),
    Text(Rect),
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DrawnMark {
    pub index: usize,
    pub shape: DrawnShape,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DrawnMarks {
    pub revision: u64,
    pub clip: Rect,
    pub dpi: u32,
    pub shapes: Vec<DrawnMark>,
}
impl DrawnMarks {
    pub fn hit_revision(&self, revision: u64, point: Point) -> Option<usize> {
        if revision != self.revision {
            return None;
        }
        hit(self, point, 6.0 * f64::from(self.dpi.max(1)) / 96.0)
    }
}
/// Euclidean distance to the ellipse, using the monotone Lagrange multiplier
/// equation in the first quadrant (major axis first). Axis points are explicit.
fn ellipse_distance(rect: Rect, point: Point) -> f64 {
    let (mut a, mut b) = (rect.width / 2.0, rect.height / 2.0);
    let (mut x, mut y) = ((point.x - rect.x - a).abs(), (point.y - rect.y - b).abs());
    if a < b {
        std::mem::swap(&mut a, &mut b);
        std::mem::swap(&mut x, &mut y);
    }
    // A zero minor radius is a segment (including the zero-length point).
    if b == 0.0 {
        return (x - a).max(0.0).hypot(y);
    }
    if a == b {
        return (x.hypot(y) - a).abs();
    }
    if x == 0.0 {
        return (y - b).abs();
    }
    let d = (a - b) * (a + b);
    if y == 0.0 {
        if d > 0.0 && a * x < d {
            let qx = a * a * x / d;
            return (qx - x).hypot(b * (1.0 - (qx / a).powi(2)).max(0.0).sqrt());
        }
        return (x - a).abs();
    }
    // Solve in u = t + b². Never recover the small minor-axis denominator
    // by subtracting nearly equal numbers when the point is near the axis.
    let mut low = b * y;
    let mut high = (a * x).hypot(b * y) + b * b;
    for _ in 0..128 {
        let u = low + (high - low) / 2.0;
        if u == low || u == high {
            break;
        }
        if (a * x / (u + d)).powi(2) + (b * y / u).powi(2) > 1.0 {
            low = u;
        } else {
            high = u;
        }
    }
    (a * a * x / (high + d) - x).hypot(b * b * y / high - y)
}
fn corners(r: Rect) -> [Point; 4] {
    [
        Point { x: r.x, y: r.y },
        Point {
            x: r.x + r.width,
            y: r.y,
        },
        Point {
            x: r.x,
            y: r.y + r.height,
        },
        Point {
            x: r.x + r.width,
            y: r.y + r.height,
        },
    ]
}
fn ellipse_inside(r: Rect, p: Point) -> bool {
    let inside = ((p.x - r.x - r.width / 2.0) / (r.width / 2.0)).powi(2)
        + ((p.y - r.y - r.height / 2.0) / (r.height / 2.0)).powi(2)
        <= 1.0;
    // Keep the orientation test dimensionless, but its boundary allowance in
    // physical pixels, shared with the outline and filled-small-shape hit.
    inside || boundary_includes(ellipse_distance(r, p), 0.0)
}
fn painted_visible(rect: Rect, ellipse: bool, clip: Rect, half: f64) -> bool {
    let outer = Rect {
        x: rect.x - half,
        y: rect.y - half,
        width: rect.width + 2.0 * half,
        height: rect.height + 2.0 * half,
    };
    if !ink_overlaps(outer, clip) {
        return false;
    }
    if !ellipse {
        let inner = Rect {
            x: rect.x + half,
            y: rect.y + half,
            width: rect.width - 2.0 * half,
            height: rect.height - 2.0 * half,
        };
        return !inner.is_valid()
            || !(boundary_includes(inner.x, clip.x)
                && boundary_includes(inner.y, clip.y)
                && boundary_includes(clip.x + clip.width, inner.x + inner.width)
                && boundary_includes(clip.y + clip.height, inner.y + inner.height));
    }
    let center = Point {
        x: rect.x + rect.width / 2.0,
        y: rect.y + rect.height / 2.0,
    };
    let nearest = Point {
        x: center.x.clamp(clip.x, clip.x + clip.width),
        y: center.y.clamp(clip.y, clip.y + clip.height),
    };
    let points = corners(clip);
    if ellipse_inside(rect, nearest) && points.iter().any(|p| !ellipse_inside(rect, *p)) {
        return true;
    }
    points
        .into_iter()
        .chain([nearest])
        // Touching the client boundary alone paints no area inside the clip.
        .any(|p| boundary_crossed(ellipse_distance(rect, p), half))
}
pub(crate) fn hit(drawn: &DrawnMarks, point: Point, tolerance: f64) -> Option<usize> {
    // Native client ownership and toolbar rectangles stay half-open. The
    // allowance below belongs to painted shapes, never to pixels outside HWND.
    if !contains(drawn.clip, point) {
        return None;
    }
    drawn
        .shapes
        .iter()
        .rev()
        .find(|entry| {
            let (rect, ellipse, width) = match entry.shape {
                DrawnShape::Text(rect) => {
                    return ink_overlaps(rect, drawn.clip) && contains_hit(rect, point);
                }
                DrawnShape::Box(rect, width) => (rect, false, width),
                DrawnShape::Ellipse(rect, width) => (rect, true, width),
            };
            let unit = f64::from(drawn.dpi.max(1)) / 96.0;
            let half = 0.75 * f64::from(width) * unit;
            let tolerance = tolerance.max(half);
            if !painted_visible(rect, ellipse, drawn.clip, half) {
                return false;
            }
            let small = boundary_crossed(rect.width.max(rect.height), 40.0 * unit);
            if ellipse {
                boundary_includes(ellipse_distance(rect, point), tolerance)
                    || (small && ellipse_inside(rect, point))
            } else {
                let outer = Rect {
                    x: rect.x - tolerance,
                    y: rect.y - tolerance,
                    width: rect.width + 2.0 * tolerance,
                    height: rect.height + 2.0 * tolerance,
                };
                let inner = Rect {
                    x: rect.x + tolerance,
                    y: rect.y + tolerance,
                    width: rect.width - 2.0 * tolerance,
                    height: rect.height - 2.0 * tolerance,
                };
                contains_hit(outer, point) && (small || !strictly_contains_hit(inner, point))
            }
        })
        .map(|entry| entry.index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ref_board::{
        model::{ItemView, Rotation90},
        render_plan::render_plan,
    };
    fn text() -> Mark {
        Mark::Text {
            at: Point { x: 0.3, y: 0.6 },
            size: 32.0,
            text: "地図😀".into(),
            color: crate::ref_board::marks::LEGACY_COLOR,
        }
    }
    #[test]
    fn json_roundtrip_limits_and_invalid_values() {
        let marks = vec![
            Mark::Ellipse {
                rect: NormRect::default(),
                color: crate::ref_board::marks::LEGACY_COLOR,
                width: crate::ref_board::marks::LEGACY_WIDTH,
            },
            Mark::Box {
                rect: NormRect::default(),
                color: crate::ref_board::marks::LEGACY_COLOR,
                width: crate::ref_board::marks::LEGACY_WIDTH,
            },
            text(),
        ];
        assert_eq!(from_json(&to_json(&marks).unwrap()).unwrap(), marks);
        assert_eq!(to_json(&[]), Ok(String::new()));
        assert_eq!(from_json(""), Ok(vec![]));
        assert!(to_json(&vec![text(); LIMIT]).is_ok());
        assert!(to_json(&vec![text(); LIMIT + 1]).is_err());
        assert!(
            from_json(&format!(
                "{{\"v\":1,\"m\":[{}]}}",
                vec!["{\"k\":\"e\",\"l\":0,\"t\":0,\"r\":1,\"b\":1}"; LIMIT + 1].join(",")
            ))
            .is_err()
        );
        assert!(valid_text(&"😀".repeat(50)));
        assert!(!valid_text(&"😀".repeat(51)));
        for text in ["", "a\nb", "a\rb", "a\0b"] {
            assert!(!valid_text(text));
        }
        for input in [
            "garbage",
            "null",
            "{}",
            "{\"v\":2,\"m\":[]}",
            "{\"v\":1,\"m\":[{\"k\":\"e\",\"l\":0,\"t\":0,\"r\":0,\"b\":1}]}",
            "{\"v\":1,\"m\":[{\"k\":\"t\",\"x\":1.1,\"y\":0,\"s\":16,\"text\":\"x\"}]}",
            "{\"v\":1,\"m\":[{\"k\":\"t\",\"x\":0,\"y\":0,\"s\":1e100,\"text\":\"x\"}]}",
            "{\"v\":1,\"m\":[{\"k\":\"t\",\"x\":0,\"y\":0,\"s\":0,\"text\":\"x\"}]}",
            "{\"v\":1,\"m\":[{\"k\":\"?\"}]}",
        ] {
            assert!(from_json(input).is_err(), "{input}");
        }
        for number in [f64::NAN, f64::INFINITY, -0.1, 1.1] {
            assert!(
                to_json(&[Mark::Ellipse {
                    rect: NormRect {
                        left: number,
                        ..NormRect::default()
                    },
                    color: LEGACY_COLOR,
                    width: LEGACY_WIDTH,
                }])
                .is_err()
            );
            assert!(!valid(&Mark::Text {
                at: Point { x: number, y: 0.0 },
                size: 16.0,
                text: "x".into(),
                color: crate::ref_board::marks::LEGACY_COLOR
            }));
        }
        for size in [f32::NAN, f32::INFINITY, 0.0, -1.0] {
            assert!(!valid(&Mark::Text {
                at: Point { x: 0.0, y: 0.0 },
                size,
                text: "x".into(),
                color: crate::ref_board::marks::LEGACY_COLOR
            }));
        }
    }
    #[test]
    fn source_client_roundtrip_all_rotations_flips_and_crops() {
        let crop = NormRect {
            left: 0.2,
            top: 0.1,
            right: 0.8,
            bottom: 0.9,
        };
        for rotation in [
            Rotation90::Deg0,
            Rotation90::Deg90,
            Rotation90::Deg180,
            Rotation90::Deg270,
        ] {
            for flip_h in [false, true] {
                for flip_v in [false, true] {
                    let view = ItemView {
                        rotation,
                        flip_h,
                        flip_v,
                        crop,
                        ..ItemView::default()
                    };
                    for preview in [None, Some(crop)] {
                        let plan = render_plan(&view, preview, 713, 997).unwrap();
                        for p in [
                            Point { x: 0.2, y: 0.1 },
                            Point { x: 0.8, y: 0.9 },
                            Point { x: 0.3, y: 0.6 },
                            Point { x: 0.0, y: 1.0 },
                        ] {
                            let back = from_client(&plan, to_client(&plan, p));
                            assert!((p.x - back.x).abs() < 1e-12 && (p.y - back.y).abs() < 1e-12);
                        }
                        let rect = client_rect(&plan, crop);
                        assert!(rect.is_valid());
                        let a = from_client(
                            &plan,
                            Point {
                                x: rect.x,
                                y: rect.y,
                            },
                        );
                        let b = from_client(
                            &plan,
                            Point {
                                x: rect.x + rect.width,
                                y: rect.y + rect.height,
                            },
                        );
                        assert!((a.x.min(b.x) - crop.left).abs() < 1e-12);
                        assert!((a.y.min(b.y) - crop.top).abs() < 1e-12);
                    }
                }
            }
        }
    }
    #[test]
    fn click_axis_minimum_reverse_and_outside_drags_fit_crop() {
        let crop = NormRect {
            left: 0.25,
            top: 0.25,
            right: 0.75,
            bottom: 0.75,
        };
        let plan = render_plan(
            &ItemView {
                crop,
                ..ItemView::default()
            },
            None,
            400,
            200,
        )
        .unwrap();
        let size = ImageSize {
            width: 800,
            height: 400,
        };
        let anchor = Point { x: 0.5, y: 0.5 };
        let make = |current, dpi| {
            shape(
                Tool::Ellipse,
                MarkDrag {
                    token: CaptureToken(1),
                    anchor,
                    current,
                    physical_anchor: to_client(&plan, anchor),
                    physical_current: to_client(&plan, current),
                },
                &plan,
                size,
                dpi,
                MarkStyle::default(),
            )
        };
        let Mark::Ellipse { rect, .. } = make(anchor, 96) else {
            unreachable!()
        };
        let client = client_rect(&plan, rect);
        assert!((client.width - 28.0).abs() < 1e-10 && (client.height - 28.0).abs() < 1e-10);
        for current in [
            Point { x: 0.7, y: 0.5 },
            Point { x: 0.5, y: 0.3 },
            Point { x: 0.1, y: 0.2 },
            Point { x: 2.0, y: 2.0 },
        ] {
            let Mark::Ellipse { rect, .. } = make(current, 192) else {
                unreachable!()
            };
            assert!(rect.is_valid());
            assert!(
                rect.left >= crop.left
                    && rect.top >= crop.top
                    && rect.right <= crop.right
                    && rect.bottom <= crop.bottom
            );
            let client = client_rect(&plan, rect);
            assert!(client.width >= 8.0 - 1e-10 && client.height >= 8.0 - 1e-10);
        }
        let tiny_plan = render_plan(&ItemView::default(), None, 2000, 2000).unwrap();
        let Mark::Box { rect, .. } = shape(
            Tool::Box,
            MarkDrag {
                token: CaptureToken(2),
                anchor,
                current: Point { x: 0.8, y: 0.5 },
                physical_anchor: to_client(&tiny_plan, anchor),
                physical_current: to_client(&tiny_plan, Point { x: 0.8, y: 0.5 }),
            },
            &tiny_plan,
            ImageSize {
                width: 10,
                height: 10,
            },
            96,
            MarkStyle::default(),
        ) else {
            unreachable!()
        };
        assert!((rect.bottom - rect.top) >= 0.1 - 1e-12);
    }
    #[test]
    fn toolbar_shared_layout_reserves_grips_and_rejects_small_images() {
        for dpi in [96, 144, 192] {
            let u = f64::from(dpi) / 96.0;
            let rect = Rect {
                x: -101.0,
                y: 15.0,
                width: 200.0 * u,
                height: 68.0 * u,
            };
            let grips = GripMetrics::assumed(dpi);
            let band = toolbar_layout(
                rect,
                dpi,
                grips,
                crate::ref_board::marks::ToolbarView::default(),
            )
            .unwrap();
            assert_eq!(band.bounds.y, rect.y + grips.y + 4.0 * u);
            assert_eq!(band.bounds.width, 100.0 * u);
            for (tool, button) in TOOLS.into_iter().zip(band.buttons) {
                assert_eq!(
                    band.tool_at(Point {
                        x: button.x + u,
                        y: button.y + u
                    }),
                    Some(tool)
                );
            }
            assert_eq!(
                band.tool_at(Point {
                    x: band.bounds.x + u,
                    y: band.bounds.y + u
                }),
                None
            );
            assert!(
                toolbar_layout(
                    Rect {
                        width: 131.0 * u,
                        ..rect
                    },
                    dpi,
                    grips,
                    crate::ref_board::marks::ToolbarView::default(),
                )
                .is_none()
            );
            assert!(
                toolbar_layout(
                    Rect {
                        height: 63.0 * u,
                        ..rect
                    },
                    dpi,
                    grips,
                    crate::ref_board::marks::ToolbarView::default(),
                )
                .is_none()
            );
        }
    }
    #[test]
    fn hit_uses_drawn_shapes_newest_first_clip_and_drawn_revision() {
        let rect = Rect {
            x: -50.0,
            y: 0.0,
            width: 150.0,
            height: 100.0,
        };
        let mut drawn = DrawnMarks {
            revision: 2,
            dpi: 96,
            clip: Rect {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
            },
            shapes: vec![DrawnMark {
                index: 0,
                shape: DrawnShape::Box(rect, 3.0),
            }],
        };
        // A clipped edge is not a new outline. Original interior stays empty.
        assert_eq!(drawn.hit_revision(2, Point { x: 1.0, y: 50.0 }), None);
        assert_eq!(drawn.hit_revision(2, Point { x: 1.0, y: 2.0 }), Some(0));
        assert_eq!(drawn.hit_revision(1, Point { x: 1.0, y: 2.0 }), None);
        assert_eq!(drawn.hit_revision(2, Point { x: -1.0, y: 2.0 }), None);
        drawn.shapes.push(DrawnMark {
            index: 1,
            shape: DrawnShape::Ellipse(
                Rect {
                    x: 10.0,
                    y: 10.0,
                    width: 28.0,
                    height: 28.0,
                },
                3.0,
            ),
        });
        assert_eq!(drawn.hit_revision(2, Point { x: 24.0, y: 24.0 }), Some(1));
        drawn.shapes.push(DrawnMark {
            index: 2,
            shape: DrawnShape::Text(Rect {
                x: 20.0,
                y: 20.0,
                width: 10.0,
                height: 10.0,
            }),
        });
        assert_eq!(drawn.hit_revision(2, Point { x: 24.0, y: 24.0 }), Some(2));
        drawn.shapes = vec![DrawnMark {
            index: 0,
            shape: DrawnShape::Ellipse(
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 100.0,
                    height: 100.0,
                },
                3.0,
            ),
        }];
        assert_eq!(drawn.hit_revision(2, Point { x: 50.0, y: 50.0 }), None);
        assert_eq!(drawn.hit_revision(2, Point { x: 50.0, y: 2.0 }), Some(0));
    }
}

#[cfg(test)]
#[path = "mark_styles_tests.rs"]
mod styles_tests;
