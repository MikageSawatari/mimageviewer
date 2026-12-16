//! Source-image annotations and shared, native-free input/drawing geometry.
use super::{
    board_state::CaptureToken,
    geometry::{GripMetrics, ImageSize, Point, Rect},
    model::NormRect,
    render_plan::RenderPlan,
};

pub(crate) const LIMIT: usize = 300;
pub(crate) const TEXT_LIMIT: usize = 100;
pub(crate) type NormPoint = Point;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Mark {
    Ellipse {
        rect: NormRect,
    },
    Box {
        rect: NormRect,
    },
    Text {
        at: NormPoint,
        size: f32,
        text: String,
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
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ToolbarView {
    pub selected: Option<Tool>,
}

pub(crate) fn valid_text(text: &str) -> bool {
    !text.is_empty()
        && !text.contains(['\r', '\n', '\0'])
        && text.encode_utf16().count() <= TEXT_LIMIT
}
pub(crate) fn valid(mark: &Mark) -> bool {
    match mark {
        Mark::Ellipse { rect } | Mark::Box { rect } => rect.is_valid(),
        Mark::Text { at, size, text } => {
            at.x.is_finite()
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
            Mark::Ellipse { rect } | Mark::Box { rect } => serde_json::json!({
                "k": if matches!(mark, Mark::Ellipse { .. }) { "e" } else { "r" },
                "l": rect.left, "t": rect.top, "r": rect.right, "b": rect.bottom,
            }),
            Mark::Text { at, size, text } => serde_json::json!({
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
            let mark = match v["k"].as_str() {
                Some(k @ ("e" | "r")) => {
                    let rect = NormRect {
                        left: number("l")?,
                        top: number("t")?,
                        right: number("r")?,
                        bottom: number("b")?,
                    };
                    if k == "e" {
                        Mark::Ellipse { rect }
                    } else {
                        Mark::Box { rect }
                    }
                }
                Some("t") => Mark::Text {
                    at: Point {
                        x: number("x")?,
                        y: number("y")?,
                    },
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
pub(crate) fn shape(
    tool: Tool,
    drag: MarkDrag,
    plan: &RenderPlan,
    size: ImageSize,
    dpi: u32,
) -> Mark {
    let unit = f64::from(dpi.max(1)) / 96.0;
    let lengths = axis_lengths(plan);
    let click = (drag.anchor.x - drag.current.x).abs() * lengths.x < 4.0 * unit
        && (drag.anchor.y - drag.current.y).abs() * lengths.y < 4.0 * unit;
    let axis = |a: f64, b: f64, pixels: f64, source: u32, low: f64, high: f64| {
        let center = if click { a } else { (a + b) / 2.0 };
        let length = if click {
            28.0 * unit / pixels
        } else {
            (a - b)
                .abs()
                .max(4.0 * unit / pixels)
                .max(1.0 / f64::from(source))
        };
        let length = length.min(high - low);
        let start = (center - length / 2.0).clamp(low, high - length);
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
    if tool == Tool::Ellipse {
        Mark::Ellipse { rect }
    } else {
        Mark::Box { rect }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ToolbarLayout {
    pub bounds: Rect,
    pub buttons: [Rect; 4],
}
pub(crate) fn contains(rect: Rect, point: Point) -> bool {
    point.x >= rect.x
        && point.y >= rect.y
        && point.x < rect.x + rect.width
        && point.y < rect.y + rect.height
}
pub(crate) fn toolbar_layout(rect: Rect, dpi: u32, grips: GripMetrics) -> Option<ToolbarLayout> {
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
    Some(ToolbarLayout {
        bounds: Rect {
            x,
            y,
            width,
            height,
        },
        buttons: std::array::from_fn(|i| Rect {
            x: x + (3.0 + 24.0 * i as f64) * u,
            y: y + 3.0 * u,
            width: 22.0 * u,
            height: 22.0 * u,
        }),
    })
}
impl ToolbarLayout {
    pub fn tool_at(self, point: Point) -> Option<Tool> {
        self.buttons
            .iter()
            .position(|rect| contains(*rect, point))
            .map(|i| TOOLS[i])
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum DrawnShape {
    Ellipse(Rect),
    Box(Rect),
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
pub(crate) fn hit(drawn: &DrawnMarks, point: Point, tolerance: f64) -> Option<usize> {
    if !contains(drawn.clip, point) {
        return None;
    }
    drawn
        .shapes
        .iter()
        .rev()
        .find(|entry| {
            let (rect, ellipse) = match entry.shape {
                DrawnShape::Text(rect) => return contains(rect, point),
                DrawnShape::Box(rect) => (rect, false),
                DrawnShape::Ellipse(rect) => (rect, true),
            };
            let small = rect.width.max(rect.height) < 40.0 * f64::from(drawn.dpi.max(1)) / 96.0;
            if ellipse {
                let x = (point.x - rect.x - rect.width / 2.0).abs();
                let y = (point.y - rect.y - rect.height / 2.0).abs();
                let inside = |rx: f64, ry: f64| {
                    rx > 0.0 && ry > 0.0 && (x / rx).powi(2) + (y / ry).powi(2) <= 1.0
                };
                inside(rect.width / 2.0 + tolerance, rect.height / 2.0 + tolerance)
                    && (small
                        || !inside(rect.width / 2.0 - tolerance, rect.height / 2.0 - tolerance))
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
                contains(outer, point) && (small || !contains(inner, point))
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
        }
    }
    #[test]
    fn json_roundtrip_limits_and_invalid_values() {
        let marks = vec![
            Mark::Ellipse {
                rect: NormRect::default(),
            },
            Mark::Box {
                rect: NormRect::default(),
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
                    }
                }])
                .is_err()
            );
            assert!(!valid(&Mark::Text {
                at: Point { x: number, y: 0.0 },
                size: 16.0,
                text: "x".into()
            }));
        }
        for size in [f32::NAN, f32::INFINITY, 0.0, -1.0] {
            assert!(!valid(&Mark::Text {
                at: Point { x: 0.0, y: 0.0 },
                size,
                text: "x".into()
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
                },
                &plan,
                size,
                dpi,
            )
        };
        let Mark::Ellipse { rect } = make(anchor, 96) else {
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
            let Mark::Ellipse { rect } = make(current, 192) else {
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
        let Mark::Box { rect } = shape(
            Tool::Box,
            MarkDrag {
                token: CaptureToken(2),
                anchor,
                current: Point { x: 0.8, y: 0.5 },
            },
            &tiny_plan,
            ImageSize {
                width: 10,
                height: 10,
            },
            96,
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
            let band = toolbar_layout(rect, dpi, grips).unwrap();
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
                    grips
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
                    grips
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
                shape: DrawnShape::Box(rect),
            }],
        };
        // A clipped edge is not a new outline. Original interior stays empty.
        assert_eq!(drawn.hit_revision(2, Point { x: 1.0, y: 50.0 }), None);
        assert_eq!(drawn.hit_revision(2, Point { x: 1.0, y: 2.0 }), Some(0));
        assert_eq!(drawn.hit_revision(1, Point { x: 1.0, y: 2.0 }), None);
        assert_eq!(drawn.hit_revision(2, Point { x: -1.0, y: 2.0 }), None);
        drawn.shapes.push(DrawnMark {
            index: 1,
            shape: DrawnShape::Ellipse(Rect {
                x: 10.0,
                y: 10.0,
                width: 28.0,
                height: 28.0,
            }),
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
            shape: DrawnShape::Ellipse(Rect {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
            }),
        }];
        assert_eq!(drawn.hit_revision(2, Point { x: 50.0, y: 50.0 }), None);
        assert_eq!(drawn.hit_revision(2, Point { x: 50.0, y: 2.0 }), Some(0));
    }
}
