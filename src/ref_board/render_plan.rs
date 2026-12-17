//! Native-free drawing coordinates. Window geometry remains owned by `geometry`.
use super::{
    display_materials::MaterialStatus,
    geometry::{ImageSize, Point, Rect, transformed_bounds},
    model::{ItemView, NormRect, Rotation90},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Transform {
    pub m11: f64,
    pub m12: f64,
    pub m21: f64,
    pub m22: f64,
    pub dx: f64,
    pub dy: f64,
}

impl Transform {
    pub fn map(self, point: Point) -> Point {
        Point {
            x: point.x * self.m11 + point.y * self.m21 + self.dx,
            y: point.x * self.m12 + point.y * self.m22 + self.dy,
        }
    }

    fn scaled(self, scale: f64) -> Self {
        Self {
            m11: self.m11 * scale,
            m12: self.m12 * scale,
            m21: self.m21 * scale,
            m22: self.m22 * scale,
            dx: self.dx * scale,
            dy: self.dy * scale,
        }
    }
}

/// Drawing resolution is independent of the native window's geometry. One
/// uniform scale preserves the image aspect even when the surface is bounded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SurfacePlan {
    pub width: u32,
    pub height: u32,
    draw_scale: f64,
}

/// Executed in this order by the native renderer and the recording layer.
/// Clear ignores the current transform, but respects the active target clip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SurfaceSetupOp {
    SetTransform(Transform),
    PushClip(Rect),
    ClearTransparent,
    PopClip,
}

impl SurfacePlan {
    pub fn new(width: u32, height: u32, maximum_size: u32) -> Option<Self> {
        if width == 0 || height == 0 || maximum_size == 0 {
            return None;
        }
        let longest = width.max(height);
        let draw_scale = (f64::from(maximum_size) / f64::from(longest)).min(1.0);
        // Round the allocation outwards, never the content. The short axis may
        // have <1 surface pixel of padding, clipped by the original HWND. This
        // keeps a uniform transform even for extremely thin native windows.
        let dimension = |value: u32| {
            (u64::from(value) * u64::from(maximum_size.min(longest))).div_ceil(u64::from(longest))
                as u32
        };
        Some(Self {
            width: dimension(width),
            height: dimension(height),
            draw_scale,
        })
    }

    pub fn drawing_transform(self, transform: Transform) -> Transform {
        transform.scaled(self.draw_scale)
    }

    pub fn visual_transform(self) -> Transform {
        Transform {
            m11: 1.0 / self.draw_scale,
            m12: 0.0,
            m21: 0.0,
            m22: 1.0 / self.draw_scale,
            dx: 0.0,
            dy: 0.0,
        }
    }

    pub fn begin_draw(self, width: u32, height: u32, offset: Point) -> [SurfaceSetupOp; 6] {
        let identity = Transform {
            m11: 1.0,
            m12: 0.0,
            m21: 0.0,
            m22: 1.0,
            dx: 0.0,
            dy: 0.0,
        };
        let client = Transform {
            dx: offset.x,
            dy: offset.y,
            ..self.drawing_transform(identity)
        };
        [
            SurfaceSetupOp::SetTransform(identity),
            SurfaceSetupOp::PushClip(Rect {
                x: offset.x,
                y: offset.y,
                width: f64::from(self.width),
                height: f64::from(self.height),
            }),
            SurfaceSetupOp::ClearTransparent,
            SurfaceSetupOp::PopClip,
            SurfaceSetupOp::SetTransform(client),
            SurfaceSetupOp::PushClip(Rect {
                x: 0.0,
                y: 0.0,
                width: f64::from(width),
                height: f64::from(height),
            }),
        ]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RenderPlan {
    /// Source bitmap coordinates are normalized, independent of worker resizing.
    pub source: NormRect,
    /// Maps a unit destination square into the physical client area.
    pub transform: Transform,
    pub opacity: f32,
    pub frame: Option<Rect>,
    pub shade: Vec<Rect>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CropOverlayInk {
    Shade,
    Outline,
    Foreground,
}

/// Both the native renderer and recording tests consume this operation order.
/// Coordinates remain in physical client pixels, before SurfacePlan scaling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CropOverlayOp {
    Fill {
        rect: Rect,
        ink: CropOverlayInk,
    },
    Stroke {
        rect: Rect,
        ink: CropOverlayInk,
        width: f64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum MarkOp {
    Ellipse {
        index: Option<usize>,
        rect: Rect,
        color: super::marks::MarkColor,
        width: f32,
    },
    Box {
        index: Option<usize>,
        rect: Rect,
        color: super::marks::MarkColor,
        width: f32,
    },
    Text {
        index: Option<usize>,
        at: Point,
        size: f32,
        text: String,
        color: super::marks::MarkColor,
    },
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ToolbarOp {
    Background(Rect),
    Selected(Rect),
    Ellipse(Rect),
    Box(Rect),
    Line(Point, Point),
    Swatch {
        rect: Rect,
        color: super::marks::MarkColor,
    },
    LineSample {
        rect: Rect,
        color: super::marks::MarkColor,
        width: f32,
    },
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DecorationOp {
    Mark(MarkOp),
    Overlay(CropOverlayOp),
    Toolbar(ToolbarOp),
}

impl RenderPlan {
    pub fn mark_ops(
        &self,
        marks: &[super::marks::Mark],
        preview: Option<&super::marks::Mark>,
        size: ImageSize,
    ) -> Vec<MarkOp> {
        use super::marks::{self, Mark};
        marks
            .iter()
            .enumerate()
            .map(|(i, mark)| (Some(i), mark))
            .chain(preview.map(|mark| (None, mark)))
            .map(|(index, mark)| match mark {
                Mark::Ellipse { rect, color, width } => MarkOp::Ellipse {
                    index,
                    rect: marks::client_rect(self, *rect),
                    color: *color,
                    width: *width,
                },
                Mark::Box { rect, color, width } => MarkOp::Box {
                    index,
                    rect: marks::client_rect(self, *rect),
                    color: *color,
                    width: *width,
                },
                Mark::Text {
                    at,
                    size: height,
                    text,
                    color,
                } => MarkOp::Text {
                    index,
                    at: marks::to_client(self, *at),
                    size: (f64::from(*height) * marks::image_scale(self, size)).max(8.0) as f32,
                    text: text.clone(),
                    color: *color,
                },
            })
            .collect()
    }
    pub fn decorations(
        &self,
        marks: &[super::marks::Mark],
        preview: Option<&super::marks::Mark>,
        size: ImageSize,
        toolbar: Option<super::marks::ToolbarView>,
        width: u32,
        height: u32,
        dpi: u32,
        grips: super::geometry::GripMetrics,
        permanent: bool,
        hover: bool,
        ready: bool,
    ) -> Vec<DecorationOp> {
        let mut ops = Vec::new();
        if ready {
            ops.extend(
                self.mark_ops(marks, preview, size)
                    .into_iter()
                    .map(DecorationOp::Mark),
            );
        }
        ops.extend(
            self.overlays(width, height, dpi, grips, permanent, hover)
                .into_iter()
                .map(DecorationOp::Overlay),
        );
        ops.extend(
            toolbar_ops(toolbar, width, height, dpi, grips)
                .into_iter()
                .map(DecorationOp::Toolbar),
        );
        ops
    }
}

pub(crate) fn toolbar_ops(
    toolbar: Option<super::marks::ToolbarView>,
    width: u32,
    height: u32,
    dpi: u32,
    grips: super::geometry::GripMetrics,
) -> Vec<ToolbarOp> {
    use super::marks::{self, Tool};
    let Some(toolbar) = toolbar else {
        return Vec::new();
    };
    let Some(layout) = marks::toolbar_layout(
        Rect {
            x: 0.0,
            y: 0.0,
            width: f64::from(width),
            height: f64::from(height),
        },
        dpi,
        grips,
        toolbar,
    ) else {
        return Vec::new();
    };
    let mut ops = vec![ToolbarOp::Background(layout.bounds)];
    let u = f64::from(dpi.max(1)) / 96.0;
    for (tool, button) in marks::TOOLS.into_iter().zip(layout.buttons) {
        if toolbar.selected == Some(tool) {
            ops.push(ToolbarOp::Selected(button));
        }
        let r = inset(button, 5.0 * u);
        let p = |x, y| Point {
            x: r.x + x * r.width,
            y: r.y + y * r.height,
        };
        match tool {
            Tool::Ellipse => ops.push(ToolbarOp::Ellipse(r)),
            Tool::Box => ops.push(ToolbarOp::Box(r)),
            Tool::Text => ops.extend([
                ToolbarOp::Line(p(0.0, 1.0), p(0.5, 0.0)),
                ToolbarOp::Line(p(0.5, 0.0), p(1.0, 1.0)),
                ToolbarOp::Line(p(0.2, 0.65), p(0.8, 0.65)),
            ]),
            Tool::Eraser => ops.extend([
                ToolbarOp::Line(p(0.0, 0.6), p(0.6, 0.0)),
                ToolbarOp::Line(p(0.6, 0.0), p(1.0, 0.4)),
                ToolbarOp::Line(p(1.0, 0.4), p(0.4, 1.0)),
                ToolbarOp::Line(p(0.4, 1.0), p(0.0, 0.6)),
                ToolbarOp::Line(p(0.25, 0.35), p(0.65, 0.75)),
            ]),
        }
    }
    if let Some(rect) = layout.style_button {
        if toolbar.style_open {
            ops.push(ToolbarOp::Selected(rect));
        }
        ops.push(ToolbarOp::Swatch {
            rect: inset(rect, 5.0 * u),
            color: toolbar.style.color,
        });
    }
    for (i, rect) in layout.colors.iter().copied().enumerate() {
        let color = marks::COLORS[i].0;
        if color == toolbar.style.color {
            ops.push(ToolbarOp::Selected(rect));
        }
        ops.push(ToolbarOp::Swatch {
            rect: inset(rect, 5.0 * u),
            color,
        });
    }
    for (i, rect) in layout.sizes.iter().copied().enumerate() {
        if toolbar.selected == Some(Tool::Text) {
            let size = marks::TEXT_SIZES[i].0;
            if size == toolbar.style.text_size {
                ops.push(ToolbarOp::Selected(rect));
            }
            let r = inset(rect, (22.0 - f64::from(size) * 0.7) * u / 2.0);
            let p = |x, y| Point {
                x: r.x + x * r.width,
                y: r.y + y * r.height,
            };
            ops.extend([
                ToolbarOp::Line(p(0.0, 1.0), p(0.5, 0.0)),
                ToolbarOp::Line(p(0.5, 0.0), p(1.0, 1.0)),
                ToolbarOp::Line(p(0.2, 0.65), p(0.8, 0.65)),
            ]);
        } else {
            let width = marks::WIDTHS[i].0;
            if width == toolbar.style.width {
                ops.push(ToolbarOp::Selected(rect));
            }
            ops.push(ToolbarOp::LineSample {
                rect: inset(rect, 4.0 * u),
                color: toolbar.style.color,
                width,
            });
        }
    }
    ops
}

impl RenderPlan {
    /// Native and recording renderers share the complete overlay order.
    /// The flash remains a DComp child above this surface, unchanged.
    pub fn overlays(
        &self,
        width: u32,
        height: u32,
        dpi: u32,
        grips: super::geometry::GripMetrics,
        permanent: bool,
        hover: bool,
    ) -> Vec<CropOverlayOp> {
        permanent_border_overlay(width, height, dpi, permanent && self.frame.is_none())
            .into_iter()
            .chain(self.crop_overlay(dpi, grips))
            .chain(border_overlay(width, height, dpi, hover))
            .collect()
    }

    pub fn crop_overlay(
        &self,
        dpi: u32,
        grips: super::geometry::GripMetrics,
    ) -> Vec<CropOverlayOp> {
        let Some(frame) = self.frame else {
            return Vec::new();
        };
        let unit = f64::from(dpi.max(1)) / 96.0;
        let mut ops = Vec::with_capacity(self.shade.len() + 18);
        ops.extend(self.shade.iter().map(|rect| CropOverlayOp::Fill {
            rect: *rect,
            ink: CropOverlayInk::Shade,
        }));
        // Inset the stroke, not the crop bounds. Full-image and subpixel crop
        // frames keep a visible outline without escaping the client clip.
        let outline_width = (3.0 * unit).min(frame.width.min(frame.height) / 2.0);
        let stroke_rect = inset(frame, outline_width / 2.0);
        ops.push(CropOverlayOp::Stroke {
            rect: stroke_rect,
            ink: CropOverlayInk::Outline,
            width: outline_width,
        });
        ops.push(CropOverlayOp::Stroke {
            rect: stroke_rect,
            ink: CropOverlayInk::Foreground,
            width: unit.min(outline_width),
        });
        for handle in crop_handles(frame, grips) {
            ops.push(CropOverlayOp::Fill {
                rect: handle,
                ink: CropOverlayInk::Outline,
            });
            ops.push(CropOverlayOp::Fill {
                rect: inset(handle, unit.min(handle.width.min(handle.height) / 3.0)),
                ink: CropOverlayInk::Foreground,
            });
        }
        ops
    }
}

fn inset(rect: Rect, amount: f64) -> Rect {
    Rect {
        x: rect.x + amount,
        y: rect.y + amount,
        width: rect.width - 2.0 * amount,
        height: rect.height - 2.0 * amount,
    }
}

/// Independent client border: no full-image preview, shading or handles.
pub(crate) fn permanent_border_overlay(
    width: u32,
    height: u32,
    dpi: u32,
    visible: bool,
) -> Vec<CropOverlayOp> {
    if !visible || width == 0 || height == 0 {
        return Vec::new();
    }
    // Two distinct inset strokes: dark outside, light inside, one logical
    // pixel each. Limit their total to half the short axis in tiny clients.
    let line = (f64::from(dpi.max(1)) / 96.0).min(f64::from(width.min(height)) / 4.0);
    let client = Rect {
        x: 0.0,
        y: 0.0,
        width: width.into(),
        height: height.into(),
    };
    vec![
        CropOverlayOp::Stroke {
            rect: inset(client, line / 2.0),
            ink: CropOverlayInk::Outline,
            width: line,
        },
        CropOverlayOp::Stroke {
            rect: inset(client, 1.5 * line),
            ink: CropOverlayInk::Foreground,
            width: line,
        },
    ]
}

/// Existing hover border; independent of the permanent border preference.
pub(crate) fn border_overlay(
    width: u32,
    height: u32,
    dpi: u32,
    visible: bool,
) -> Vec<CropOverlayOp> {
    if !visible || width == 0 || height == 0 {
        return vec![];
    }
    let unit = f64::from(dpi.max(1)) / 96.0;
    let thickness = (3.0 * unit).min(f64::from(width.min(height)) / 2.0);
    let rect = inset(
        Rect {
            x: 0.0,
            y: 0.0,
            width: f64::from(width),
            height: f64::from(height),
        },
        thickness / 2.0,
    );
    vec![
        CropOverlayOp::Stroke {
            rect,
            ink: CropOverlayInk::Outline,
            width: thickness,
        },
        CropOverlayOp::Stroke {
            rect,
            ink: CropOverlayInk::Foreground,
            width: unit.min(thickness),
        },
    ]
}

/// Clockwise from the top-left corner, alternating corners and edge midpoints.
/// Handles use the same OS edge widths as hit testing and stay INSIDE. Centering them
/// across the crop boundary would draw controls in the new-crop input region.
pub(crate) fn crop_handles(frame: Rect, grips: super::geometry::GripMetrics) -> [Rect; 8] {
    let layout = grips.layout(frame);
    [
        (0, 0),
        (1, 0),
        (2, 0),
        (2, 1),
        (2, 2),
        (1, 2),
        (0, 2),
        (0, 1),
    ]
    .map(|(x, y)| Rect {
        x: frame.x + layout.x.handles[x].start,
        y: frame.y + layout.y.handles[y].start,
        width: layout.x.handles[x].length(),
        height: layout.y.handles[y].length(),
    })
}

pub(crate) fn placeholder_text(status: MaterialStatus) -> Option<&'static str> {
    match status {
        MaterialStatus::Failed => Some("画像を読めません"),
        MaterialStatus::OverBudget => Some("画像が多すぎます"),
        _ => None,
    }
}

/// Only the existing window geometry determines the size; this maps pixels into
/// its rounded client size and does not compute another window rectangle/scale.
pub(crate) fn render_plan(
    view: &ItemView,
    preview: Option<NormRect>,
    width: u32,
    height: u32,
) -> Option<RenderPlan> {
    if !view.is_valid() || width == 0 || height == 0 || preview.is_some_and(|p| !p.is_valid()) {
        return None;
    }
    let orient = |mut x: f64, mut y: f64| {
        if view.flip_h {
            x = 1.0 - x;
        }
        if view.flip_v {
            y = 1.0 - y;
        }
        let (x, y) = match view.rotation {
            Rotation90::Deg0 => (x, y),
            Rotation90::Deg90 => (1.0 - y, x),
            Rotation90::Deg180 => (1.0 - x, 1.0 - y),
            Rotation90::Deg270 => (y, 1.0 - x),
        };
        Point {
            x: x * f64::from(width),
            y: y * f64::from(height),
        }
    };
    let a = orient(0.0, 0.0);
    let b = orient(1.0, 0.0);
    let c = orient(0.0, 1.0);
    let transform = Transform {
        m11: b.x - a.x,
        m12: b.y - a.y,
        m21: c.x - a.x,
        m22: c.y - a.y,
        dx: a.x,
        dy: a.y,
    };
    let frame = preview.and_then(|crop| {
        // Use the same source-axis crop geometry as the reducer. Measuring
        // width before reflection also preserves extremely narrow crops whose
        // two reflected corner coordinates round to the same float.
        let unit = transformed_bounds(
            ImageSize {
                width: 1,
                height: 1,
            },
            &ItemView {
                crop,
                ..view.clone()
            },
        )?;
        Some(Rect {
            x: unit.x * f64::from(width),
            y: unit.y * f64::from(height),
            width: unit.width * f64::from(width),
            height: unit.height * f64::from(height),
        })
    });
    let mut shade = Vec::new();
    if let Some(frame) = frame {
        let w = f64::from(width);
        let h = f64::from(height);
        let right = frame.x + frame.width;
        let bottom = frame.y + frame.height;
        shade.extend(
            [
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: w,
                    height: frame.y,
                },
                Rect {
                    x: 0.0,
                    y: bottom,
                    width: w,
                    height: h - bottom,
                },
                Rect {
                    x: 0.0,
                    y: frame.y,
                    width: frame.x,
                    height: frame.height,
                },
                Rect {
                    x: right,
                    y: frame.y,
                    width: w - right,
                    height: frame.height,
                },
            ]
            .into_iter()
            .filter(|rect| rect.width > 0.0 && rect.height > 0.0),
        );
    }
    Some(RenderPlan {
        source: if preview.is_some() {
            NormRect::default()
        } else {
            view.crop
        },
        transform,
        opacity: view.opacity,
        frame,
        shade,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn open_style_button_and_preset_choices_have_selected_backgrounds() {
        use crate::ref_board::marks::{self, MarkStyle, Tool, ToolbarView};
        let grips = crate::ref_board::geometry::GripMetrics::assumed(96);
        for tool in [Tool::Box, Tool::Text] {
            let view = ToolbarView {
                selected: Some(tool),
                style_open: true,
                style: MarkStyle {
                    color: marks::COLORS[2].0,
                    width: marks::WIDTHS[2].0,
                    text_size: marks::TEXT_SIZES[0].0,
                },
            };
            let band = marks::toolbar_layout(
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 300.0,
                    height: 180.0,
                },
                96,
                grips,
                view,
            )
            .unwrap();
            let ops = toolbar_ops(Some(view), 300, 180, 96, grips);
            assert!(ops.contains(&ToolbarOp::Selected(band.style_button.unwrap())));
            for (i, rect) in band.colors.iter().enumerate() {
                assert_eq!(ops.contains(&ToolbarOp::Selected(*rect)), i == 2);
            }
            for (i, rect) in band.sizes.iter().enumerate() {
                assert_eq!(
                    ops.contains(&ToolbarOp::Selected(*rect)),
                    i == if tool == Tool::Text { 0 } else { 2 }
                );
            }
            let ops = toolbar_ops(
                Some(ToolbarView {
                    style_open: false,
                    ..view
                }),
                300,
                180,
                96,
                grips,
            );
            assert!(!ops.contains(&ToolbarOp::Selected(band.style_button.unwrap())));
        }
    }

    #[test]
    fn styled_mark_ops_and_toolbar_samples_share_values_order_and_layout() {
        use super::*;
        use crate::ref_board::marks::{self, Mark, MarkColor, MarkStyle, Tool, ToolbarView};
        let plan = render_plan(&ItemView::default(), None, 300, 180).unwrap();
        let color = MarkColor(0x123456);
        let mark = Mark::Box {
            rect: NormRect::default(),
            color,
            width: 7.5,
        };
        let ops = plan.mark_ops(
            &[mark],
            None,
            ImageSize {
                width: 300,
                height: 180,
            },
        );
        assert!(matches!(ops[0],MarkOp::Box { color:c,width:7.5,.. } if c==color));
        let marks = [
            Mark::Ellipse {
                rect: NormRect::default(),
                color,
                width: 5.0,
            },
            Mark::Text {
                at: Point { x: 0.5, y: 0.5 },
                size: 24.0,
                text: "style".into(),
                color,
            },
        ];
        let ops = plan.mark_ops(
            &marks,
            None,
            ImageSize {
                width: 300,
                height: 180,
            },
        );
        assert!(matches!(ops[0],MarkOp::Ellipse { color:c,width:5.0,.. } if c==color));
        assert!(matches!(ops[1],MarkOp::Text { color:c,size:24.0,.. } if c==color));
        let grips = crate::ref_board::geometry::GripMetrics::assumed(96);
        let view = ToolbarView {
            selected: Some(Tool::Box),
            style_open: true,
            style: MarkStyle {
                color,
                width: 5.0,
                text_size: 24.0,
            },
        };
        let band = marks::toolbar_layout(
            Rect {
                x: 0.0,
                y: 0.0,
                width: 300.0,
                height: 180.0,
            },
            96,
            grips,
            view,
        )
        .unwrap();
        let ops = toolbar_ops(Some(view), 300, 180, 96, grips);
        assert_eq!(ops[0], ToolbarOp::Background(band.bounds));
        let swatches: Vec<_> = ops
            .iter()
            .filter_map(|op| match op {
                ToolbarOp::Swatch { rect, color } => Some((*rect, *color)),
                _ => None,
            })
            .collect();
        assert_eq!(swatches.len(), 7);
        for (i, r) in band.colors.iter().enumerate() {
            assert_eq!(swatches[i + 1], (inset(*r, 5.0), marks::COLORS[i].0));
            assert_eq!(
                band.hit(Point {
                    x: r.x + 11.0,
                    y: r.y + 11.0
                }),
                Some(marks::ToolbarHit::Color(i))
            );
        }
        let lines: Vec<_> = ops
            .iter()
            .filter_map(|op| match op {
                ToolbarOp::LineSample { rect, color, width } => Some((*rect, *color, *width)),
                _ => None,
            })
            .collect();
        for i in 0..3 {
            assert_eq!(
                lines[i],
                (inset(band.sizes[i], 4.0), color, marks::WIDTHS[i].0)
            );
        }
        let ops = toolbar_ops(
            Some(ToolbarView {
                selected: Some(Tool::Text),
                ..view
            }),
            300,
            180,
            96,
            grips,
        );
        assert!(
            !ops.iter()
                .any(|op| matches!(op, ToolbarOp::LineSample { .. }))
        );
        assert_eq!(
            ops.iter()
                .filter(|op| matches!(op, ToolbarOp::Line(..)))
                .count(),
            // Tool row: text "A" 3 + eraser 5; size samples: three "A" x 3.
            17
        );
    }
    #[test]
    fn marks_follow_cropped_source_and_draw_before_overlays_then_toolbar() {
        use crate::ref_board::marks::{Mark, Tool, ToolbarView};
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
            200,
            100,
        )
        .unwrap();
        let marks = vec![
            Mark::Box {
                rect: crop,
                color: crate::ref_board::marks::LEGACY_COLOR,
                width: crate::ref_board::marks::LEGACY_WIDTH,
            },
            Mark::Text {
                at: Point { x: 0.5, y: 0.5 },
                size: 1.0,
                text: "地点".into(),
                color: crate::ref_board::marks::LEGACY_COLOR,
            },
        ];
        let ops = plan.decorations(
            &marks,
            None,
            ImageSize {
                width: 1000,
                height: 500,
            },
            Some(ToolbarView {
                selected: Some(Tool::Box),
                style: crate::ref_board::marks::MarkStyle::default(),
                style_open: false,
            }),
            200,
            100,
            96,
            crate::ref_board::geometry::GripMetrics::assumed(96),
            true,
            true,
            true,
        );
        assert_eq!(
            ops[0],
            DecorationOp::Mark(MarkOp::Box {
                color: crate::ref_board::marks::LEGACY_COLOR,
                width: crate::ref_board::marks::LEGACY_WIDTH,
                index: Some(0),
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 200.0,
                    height: 100.0
                }
            })
        );
        assert_eq!(
            ops[1],
            DecorationOp::Mark(MarkOp::Text {
                color: crate::ref_board::marks::LEGACY_COLOR,
                index: Some(1),
                at: Point { x: 100.0, y: 50.0 },
                size: 8.0,
                text: "地点".into()
            })
        );
        let overlay = ops
            .iter()
            .position(|op| matches!(op, DecorationOp::Overlay(_)))
            .unwrap();
        let toolbar = ops
            .iter()
            .position(|op| matches!(op, DecorationOp::Toolbar(_)))
            .unwrap();
        assert_eq!(overlay, 2);
        assert!(
            toolbar > overlay
                && ops[toolbar..]
                    .iter()
                    .all(|op| matches!(op, DecorationOp::Toolbar(_)))
        );
        let normal = plan.mark_ops(
            &[Mark::Text {
                at: Point { x: 0.5, y: 0.5 },
                size: 32.0,
                text: "x".into(),
                color: crate::ref_board::marks::LEGACY_COLOR,
            }],
            None,
            ImageSize {
                width: 1000,
                height: 500,
            },
        );
        assert!(matches!(normal[0], MarkOp::Text { size, .. } if (size-12.8).abs()<1e-5));
        // Existing marks outside crop remain whole; client clipping owns visibility.
        let outside = plan.mark_ops(
            &[Mark::Ellipse {
                rect: NormRect::default(),
                color: crate::ref_board::marks::LEGACY_COLOR,
                width: crate::ref_board::marks::LEGACY_WIDTH,
            }],
            None,
            ImageSize {
                width: 1000,
                height: 500,
            },
        );
        assert_eq!(
            outside[0],
            MarkOp::Ellipse {
                color: crate::ref_board::marks::LEGACY_COLOR,
                width: crate::ref_board::marks::LEGACY_WIDTH,
                index: Some(0),
                rect: Rect {
                    x: -100.0,
                    y: -50.0,
                    width: 400.0,
                    height: 200.0
                }
            }
        );
    }
    #[test]
    fn permanent_border_is_two_inside_lines_scaled_for_dpi_and_tiny_clients() {
        for dpi in [96, 144, 192] {
            for (width, height) in [(800, 400), (1, 1), (1, 20), (3, 2)] {
                let ops = permanent_border_overlay(width, height, dpi, true);
                assert_eq!(ops.len(), 2);
                let line = (f64::from(dpi) / 96.0).min(f64::from(width.min(height)) / 4.0);
                for (op, ink, inset_by) in [
                    (ops[0], CropOverlayInk::Outline, line / 2.0),
                    (ops[1], CropOverlayInk::Foreground, 1.5 * line),
                ] {
                    let CropOverlayOp::Stroke {
                        rect,
                        ink: actual,
                        width: actual_width,
                    } = op
                    else {
                        panic!("stroke")
                    };
                    assert_eq!(actual, ink);
                    assert_eq!(actual_width, line);
                    assert_eq!(rect.x, inset_by);
                    assert_eq!(rect.y, inset_by);
                    assert!(rect.is_valid());
                    assert!(rect.x - line / 2.0 >= 0.0 && rect.y - line / 2.0 >= 0.0);
                    assert!(rect.x + rect.width + line / 2.0 <= f64::from(width));
                    assert!(rect.y + rect.height + line / 2.0 <= f64::from(height));
                }
                assert!(permanent_border_overlay(width, height, dpi, false).is_empty());
            }
        }
        assert!(permanent_border_overlay(0, 10, 96, true).is_empty());
        assert!(permanent_border_overlay(10, 0, 96, true).is_empty());
    }

    #[test]
    fn permanent_border_precedes_hover_and_is_suppressed_only_by_c_preview() {
        let view = ItemView {
            opacity: 0.4,
            ..Default::default()
        };
        let grips = crate::ref_board::geometry::GripMetrics::assumed(96);
        let plan = render_plan(&view, None, 800, 400).unwrap();
        let permanent = permanent_border_overlay(800, 400, 96, true);
        let hover = border_overlay(800, 400, 96, true);
        assert_eq!(
            plan.overlays(800, 400, 96, grips, true, true),
            [permanent.clone(), hover.clone()].concat()
        );
        assert_eq!(plan.overlays(800, 400, 96, grips, false, true), hover);
        assert_eq!(plan.overlays(800, 400, 96, grips, true, false), permanent);
        assert_eq!(plan.opacity, 0.4);
        let preview = render_plan(&view, Some(NormRect::default()), 800, 400).unwrap();
        assert_eq!(
            preview.overlays(800, 400, 96, grips, true, true),
            preview.overlays(800, 400, 96, grips, false, true)
        );
        assert_eq!(
            preview.overlays(800, 400, 96, grips, true, false),
            preview.crop_overlay(96, grips)
        );
    }
    #[test]
    fn crop_handles_use_resolved_anisotropic_grips_inside_the_same_hit_regions() {
        use crate::ref_board::geometry::GripMetrics;
        for (dpi, fx, fy, pad) in [(96, 6, 4, 4), (144, 9, 6, 6)] {
            let metrics = GripMetrics::from_system(dpi, fx, fy, pad).unwrap();
            for (width, height) in [
                (200, 100),
                (30, 40),
                (45, 60),
                (17, 17),
                (18, 18),
                (25, 25),
                (8, 6),
                (1, 1),
            ] {
                let plan = render_plan(
                    &ItemView::default(),
                    Some(NormRect::default()),
                    width,
                    height,
                )
                .unwrap();
                let frame = plan.frame.unwrap();
                let handles = crop_handles(frame, metrics);
                let layout = metrics.layout(frame);
                for (index, handle) in handles.into_iter().enumerate() {
                    let (x, y) = [
                        (0, 0),
                        (1, 0),
                        (2, 0),
                        (2, 1),
                        (2, 2),
                        (1, 2),
                        (0, 2),
                        (0, 1),
                    ][index];
                    let expected = (layout.x.handles[x].length(), layout.y.handles[y].length());
                    assert_eq!((handle.width, handle.height), expected);
                    assert!(handle.x >= frame.x && handle.y >= frame.y);
                    assert!(handle.x + handle.width <= frame.x + frame.width);
                    assert!(handle.y + handle.height <= frame.y + frame.height);
                    let point = Point {
                        x: handle.x + handle.width / 2.0,
                        y: handle.y + handle.height / 2.0,
                    };
                    let expected_hit = handle_hit(index);
                    assert_eq!(hit_test(frame, point, metrics), expected_hit);
                    for y in (handle.y.ceil() as i32)..((handle.y + handle.height).ceil() as i32) {
                        for x in (handle.x.ceil() as i32)..((handle.x + handle.width).ceil() as i32)
                        {
                            assert_eq!(
                                hit_test(
                                    frame,
                                    Point {
                                        x: x.into(),
                                        y: y.into()
                                    },
                                    metrics
                                ),
                                expected_hit,
                                "handle={index} point={x},{y} frame={frame:?}"
                            );
                        }
                    }
                }
                let ops = plan.crop_overlay(dpi, metrics);
                let outlines: Vec<_> = ops
                    .iter()
                    .filter_map(|op| match op {
                        CropOverlayOp::Fill {
                            rect,
                            ink: CropOverlayInk::Outline,
                        } => Some(*rect),
                        _ => None,
                    })
                    .collect();
                assert_eq!(outlines, handles);
            }
        }
    }
    use super::*;
    use crate::ref_board::geometry::{
        Hit, ImageSize, WindowGeometry, hit_test, source_point, transformed_bounds, window_geometry,
    };

    fn handle_hit(index: usize) -> Hit {
        let (left, right, top, bottom) = [
            (true, false, true, false),
            (false, false, true, false),
            (false, true, true, false),
            (false, true, false, false),
            (false, true, false, true),
            (false, false, false, true),
            (true, false, false, true),
            (true, false, false, false),
        ][index];
        Hit::Edge {
            left,
            right,
            top,
            bottom,
        }
    }

    #[test]
    fn narrow_crop_middle_handles_reserve_their_whole_integer_area_for_one_edge() {
        use crate::ref_board::geometry::GripMetrics;
        for (dpi, width, height) in [(96, 30, 40), (144, 45, 60)] {
            let metrics = GripMetrics::assumed(dpi);
            let frame = Rect {
                x: -100.0,
                y: 200.0,
                width: width.into(),
                height: height.into(),
            };
            for (index, handle) in crop_handles(frame, metrics).into_iter().enumerate() {
                for y in (handle.y.ceil() as i32)..((handle.y + handle.height).ceil() as i32) {
                    for x in (handle.x.ceil() as i32)..((handle.x + handle.width).ceil() as i32) {
                        assert_eq!(
                            hit_test(
                                frame,
                                Point {
                                    x: x.into(),
                                    y: y.into()
                                },
                                metrics
                            ),
                            handle_hit(index)
                        );
                    }
                }
            }
            if dpi == 96 {
                assert_eq!(
                    hit_test(
                        frame,
                        Point {
                            x: frame.x + 12.0,
                            y: frame.y + 4.0
                        },
                        metrics
                    ),
                    handle_hit(1)
                );
            }
        }
    }

    #[test]
    fn hover_border_recording_is_two_dpi_strokes_without_crop_preview_or_handles() {
        let view = ItemView {
            crop: NormRect {
                left: 0.1,
                top: 0.2,
                right: 0.8,
                bottom: 0.9,
            },
            ..Default::default()
        };
        for dpi in [96, 144, 192] {
            let plan = render_plan(&view, None, 800, 400).unwrap();
            let before = plan.clone();
            let ops = border_overlay(800, 400, dpi, true);
            assert_eq!(ops.len(), 2);
            assert!(matches!(
                ops[0],
                CropOverlayOp::Stroke {
                    ink: CropOverlayInk::Outline,
                    ..
                }
            ));
            assert!(matches!(
                ops[1],
                CropOverlayOp::Stroke {
                    ink: CropOverlayInk::Foreground,
                    ..
                }
            ));
            assert!(
                matches!(ops[1],CropOverlayOp::Stroke {width,..} if width==f64::from(dpi)/96.0)
            );
            assert_eq!(plan, before);
            assert_eq!(plan.source, view.crop);
            assert!(
                plan.frame.is_none()
                    && plan.shade.is_empty()
                    && plan
                        .crop_overlay(dpi, crate::ref_board::geometry::GripMetrics::assumed(dpi))
                        .is_empty()
            );
            assert!(border_overlay(800, 400, dpi, false).is_empty());
        }
    }

    #[test]
    fn crop_overlay_recording_orders_dim_frame_and_eight_outlined_handles() {
        let plan = render_plan(
            &ItemView::default(),
            Some(NormRect {
                left: 0.125,
                top: 0.25,
                right: 0.75,
                bottom: 0.875,
            }),
            800,
            600,
        )
        .unwrap();
        let ops = plan.crop_overlay(96, crate::ref_board::geometry::GripMetrics::assumed(96));
        assert_eq!(ops.len(), 4 + 2 + 8 * 2);
        assert_eq!(
            &ops[..4],
            &plan
                .shade
                .iter()
                .map(|rect| CropOverlayOp::Fill {
                    rect: *rect,
                    ink: CropOverlayInk::Shade,
                })
                .collect::<Vec<_>>(),
        );
        let stroke = Rect {
            x: 101.5,
            y: 151.5,
            width: 497.0,
            height: 372.0,
        };
        assert_eq!(
            ops[4],
            CropOverlayOp::Stroke {
                rect: stroke,
                ink: CropOverlayInk::Outline,
                width: 3.0,
            }
        );
        assert_eq!(
            ops[5],
            CropOverlayOp::Stroke {
                rect: stroke,
                ink: CropOverlayInk::Foreground,
                width: 1.0,
            }
        );
        // Explicit screen positions, independent of the implementation helper.
        for (pair, (x, y)) in ops[6..].chunks_exact(2).zip([
            (100.0, 150.0),
            (346.0, 150.0),
            (592.0, 150.0),
            (592.0, 333.5),
            (592.0, 517.0),
            (346.0, 517.0),
            (100.0, 517.0),
            (100.0, 333.5),
        ]) {
            assert_eq!(
                pair[0],
                CropOverlayOp::Fill {
                    rect: Rect {
                        x,
                        y,
                        width: 8.0,
                        height: 8.0
                    },
                    ink: CropOverlayInk::Outline,
                }
            );
            assert_eq!(
                pair[1],
                CropOverlayOp::Fill {
                    rect: Rect {
                        x: x + 1.0,
                        y: y + 1.0,
                        width: 6.0,
                        height: 6.0
                    },
                    ink: CropOverlayInk::Foreground,
                }
            );
        }
        assert!(
            render_plan(&ItemView::default(), None, 800, 600)
                .unwrap()
                .crop_overlay(96, crate::ref_board::geometry::GripMetrics::assumed(96))
                .is_empty()
        );
    }

    #[test]
    fn crop_overlay_handles_follow_rotated_flipped_frame_and_dpi_hit_regions() {
        let crop = NormRect {
            left: 0.125,
            top: 0.25,
            right: 0.75,
            bottom: 0.875,
        };
        let expected_edges = [
            (true, false, true, false),
            (false, false, true, false),
            (false, true, true, false),
            (false, true, false, false),
            (false, true, false, true),
            (false, false, false, true),
            (true, false, false, true),
            (true, false, false, false),
        ];
        for rotation in [
            Rotation90::Deg0,
            Rotation90::Deg90,
            Rotation90::Deg180,
            Rotation90::Deg270,
        ] {
            for (flip_h, flip_v) in [(false, false), (true, false), (false, true), (true, true)] {
                let view = ItemView {
                    rotation,
                    flip_h,
                    flip_v,
                    ..ItemView::default()
                };
                let plan = render_plan(&view, Some(crop), 800, 600).unwrap();
                let frame = plan.frame.unwrap();
                for dpi in [96, 144, 192, 288] {
                    let side = 8.0 * f64::from(dpi) / 96.0;
                    for (handle, (left, right, top, bottom)) in
                        crop_handles(frame, crate::ref_board::geometry::GripMetrics::assumed(dpi))
                            .into_iter()
                            .zip(expected_edges)
                    {
                        assert_eq!((handle.width, handle.height), (side, side));
                        if left {
                            assert_eq!(handle.x, frame.x);
                        }
                        if right {
                            assert_eq!(handle.x + side, frame.x + frame.width);
                        }
                        if top {
                            assert_eq!(handle.y, frame.y);
                        }
                        if bottom {
                            assert_eq!(handle.y + side, frame.y + frame.height);
                        }
                        for point in [
                            Point {
                                x: handle.x,
                                y: handle.y,
                            },
                            Point {
                                x: handle.x + side,
                                y: handle.y,
                            },
                            Point {
                                x: handle.x,
                                y: handle.y + side,
                            },
                            Point {
                                x: handle.x + side,
                                y: handle.y + side,
                            },
                            Point {
                                x: handle.x + side / 2.0,
                                y: handle.y + side / 2.0,
                            },
                        ] {
                            assert_eq!(
                                hit_test(
                                    frame,
                                    point,
                                    crate::ref_board::geometry::GripMetrics::assumed(dpi)
                                ),
                                Hit::Edge {
                                    left,
                                    right,
                                    top,
                                    bottom
                                }
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn crop_overlay_bounds_and_surface_roundtrip_cover_full_thin_and_subpixel_frames() {
        for (width, height) in [(1, 1), (1, 257), (257, 1), (257, 129), (713, 997)] {
            for crop in [
                NormRect::default(),
                NormRect {
                    left: 0.0,
                    top: 0.0,
                    right: 0.001,
                    bottom: 0.001,
                },
                NormRect {
                    left: 0.999,
                    top: 0.999,
                    right: 1.0,
                    bottom: 1.0,
                },
            ] {
                for dpi in [96, 192] {
                    let plan =
                        render_plan(&ItemView::default(), Some(crop), width, height).unwrap();
                    let frame = plan.frame.unwrap();
                    let surface = SurfacePlan::new(width, height, 64).unwrap();
                    let draw = surface.drawing_transform(Transform {
                        m11: 1.0,
                        m12: 0.0,
                        m21: 0.0,
                        m22: 1.0,
                        dx: 0.0,
                        dy: 0.0,
                    });
                    for op in plan
                        .crop_overlay(dpi, crate::ref_board::geometry::GripMetrics::assumed(dpi))
                    {
                        let (rect, ink, stroke_width) = match op {
                            CropOverlayOp::Fill { rect, ink } => (rect, ink, 0.0),
                            CropOverlayOp::Stroke { rect, ink, width } => (rect, ink, width),
                        };
                        assert!(rect.is_valid());
                        let half_stroke = stroke_width / 2.0;
                        let bounds = if ink == CropOverlayInk::Shade {
                            Rect {
                                x: 0.0,
                                y: 0.0,
                                width: f64::from(width),
                                height: f64::from(height),
                            }
                        } else {
                            frame
                        };
                        assert!(rect.x - half_stroke >= bounds.x - 1e-10);
                        assert!(rect.y - half_stroke >= bounds.y - 1e-10);
                        assert!(
                            rect.x + rect.width + half_stroke <= bounds.x + bounds.width + 1e-10
                        );
                        assert!(
                            rect.y + rect.height + half_stroke <= bounds.y + bounds.height + 1e-10
                        );
                        for original in [
                            Point {
                                x: rect.x,
                                y: rect.y,
                            },
                            Point {
                                x: rect.x + rect.width,
                                y: rect.y + rect.height,
                            },
                        ] {
                            let displayed = surface.visual_transform().map(draw.map(original));
                            assert!((displayed.x - original.x).abs() < 1e-10);
                            assert!((displayed.y - original.y).abs() < 1e-10);
                        }
                    }
                }
            }
        }
        // Reflection must not erase a valid, extremely narrow crop before
        // planning the overlay. Geometry measures its size before reflecting.
        let view = ItemView {
            flip_h: true,
            flip_v: true,
            ..ItemView::default()
        };
        let plan = render_plan(
            &view,
            Some(NormRect {
                left: 0.0,
                top: 0.0,
                right: 1e-20,
                bottom: 1e-20,
            }),
            100,
            100,
        )
        .unwrap();
        assert!(plan.frame.unwrap().is_valid());
        for op in plan.crop_overlay(96, crate::ref_board::geometry::GripMetrics::assumed(96)) {
            let rect = match op {
                CropOverlayOp::Fill { rect, .. } | CropOverlayOp::Stroke { rect, .. } => rect,
            };
            assert!(rect.is_valid());
        }
    }

    #[test]
    fn surface_setup_clears_integer_allocation_before_fractional_client_clip_at_atlas_offset() {
        // Execute the same operation stream as draw_commands. Clips are fixed
        // in target coordinates at PushClip; Clear respects clips, not transforms.
        struct RecordingContext {
            transform: Transform,
            clips: Vec<Rect>,
            clears: Vec<Rect>,
        }
        impl RecordingContext {
            fn execute(&mut self, op: SurfaceSetupOp) {
                match op {
                    SurfaceSetupOp::SetTransform(transform) => self.transform = transform,
                    SurfaceSetupOp::PushClip(rect) => {
                        assert!(
                            self.clips.is_empty(),
                            "allocation clip must be removed before client clip"
                        );
                        let start = self.transform.map(Point {
                            x: rect.x,
                            y: rect.y,
                        });
                        let end = self.transform.map(Point {
                            x: rect.x + rect.width,
                            y: rect.y + rect.height,
                        });
                        self.clips.push(Rect {
                            x: start.x,
                            y: start.y,
                            width: end.x - start.x,
                            height: end.y - start.y,
                        });
                    }
                    SurfaceSetupOp::ClearTransparent => self.clears.push(
                        *self
                            .clips
                            .last()
                            .expect("bound clear to the allocated atlas region"),
                    ),
                    SurfaceSetupOp::PopClip => {
                        self.clips.pop().expect("balanced allocation clip");
                    }
                }
            }
        }
        for (width, height) in [(257, 129), (129, 257), (713, 997)] {
            let surface = SurfacePlan::new(width, height, 64).unwrap();
            let offset = Point { x: 17.0, y: 23.0 };
            let mut recording = RecordingContext {
                // A preceding draw may leave any transform. Setup must reset it
                // before clipping the integer allocation in atlas coordinates.
                transform: surface.visual_transform(),
                clips: Vec::new(),
                clears: Vec::new(),
            };
            for op in surface.begin_draw(width, height, offset) {
                recording.execute(op);
            }
            let allocated = Rect {
                x: offset.x,
                y: offset.y,
                width: f64::from(surface.width),
                height: f64::from(surface.height),
            };
            assert_eq!(recording.clears, [allocated]);
            let client = *recording.clips.last().unwrap();
            assert_eq!((client.x, client.y), (offset.x, offset.y));
            assert!(client.width <= allocated.width && client.height <= allocated.height);
            assert!(
                client.width < allocated.width || client.height < allocated.height,
                "exercise fractional padding that must also be cleared"
            );
            // End of native draw_commands removes the client clip.
            recording.execute(SurfaceSetupOp::PopClip);
            assert!(recording.clips.is_empty());
        }
    }

    #[test]
    fn surface_plan_bounds_allocations_without_changing_aspect_or_thin_windows() {
        for (width, height, limit, expected) in [
            (63, 31, 64, (63, 31)),
            (64, 32, 64, (64, 32)),
            (128, 64, 64, (64, 32)),
            (257, 129, 64, (64, 33)),
            (129, 257, 64, (33, 64)),
            (1, u32::MAX, 64, (1, 64)),
            (u32::MAX, 1, 1, (1, 1)),
            (u32::MAX, u32::MAX, u32::MAX, (u32::MAX, u32::MAX)),
        ] {
            let plan = SurfacePlan::new(width, height, limit).unwrap();
            assert_eq!((plan.width, plan.height), expected);
            assert!(plan.width <= limit && plan.height <= limit);
            let visual = plan.visual_transform();
            assert_eq!(visual.m11, visual.m22);
            let draw = plan.drawing_transform(Transform {
                m11: 1.0,
                m12: 0.0,
                m21: 0.0,
                m22: 1.0,
                dx: 0.0,
                dy: 0.0,
            });
            for point in [
                Point { x: 0.0, y: 0.0 },
                Point {
                    x: f64::from(width),
                    y: f64::from(height),
                },
            ] {
                let surface = draw.map(point);
                assert!(surface.x <= f64::from(plan.width));
                assert!(surface.y <= f64::from(plan.height));
                let displayed = visual.map(surface);
                assert!((displayed.x - point.x).abs() <= f64::from(width) * 1e-12);
                assert!((displayed.y - point.y).abs() <= f64::from(height) * 1e-12);
            }
        }
        assert!(SurfacePlan::new(0, 1, 64).is_none());
        assert!(SurfacePlan::new(1, 0, 64).is_none());
        assert!(SurfacePlan::new(1, 1, 0).is_none());
    }

    #[test]
    fn recording_renderer_zoom_past_small_surface_limit_preserves_window_and_preview() {
        #[derive(Default)]
        struct RecordingRenderer {
            allocated: Option<(u32, u32)>,
            allocations: Vec<(u32, u32)>,
            frames: Vec<(WindowGeometry, SurfacePlan, RenderPlan)>,
        }
        impl RecordingRenderer {
            fn draw(&mut self, window: WindowGeometry, view: &ItemView, preview: Option<NormRect>) {
                // The real renderer uses these same plans for initial allocation,
                // subsequent drawing and DComp presentation. A tiny fake device
                // catches an accidental return to native-size allocation.
                let width = window.rect.width as u32;
                let height = window.rect.height as u32;
                let surface = SurfacePlan::new(width, height, 64).unwrap();
                let render = render_plan(view, preview, width, height).unwrap();
                let size = (surface.width, surface.height);
                assert!(
                    size.0 <= 64 && size.1 <= 64,
                    "fake device rejected allocation"
                );
                if self.allocated != Some(size) {
                    self.allocations.push(size);
                    self.allocated = Some(size);
                }
                self.frames.push((window, surface, render));
            }
        }
        let crop = NormRect {
            left: 0.25,
            top: 0.125,
            right: 0.75,
            bottom: 0.875,
        };
        let view = ItemView {
            rotation: Rotation90::Deg90,
            flip_h: true,
            opacity: 0.35,
            ..ItemView::default()
        };
        let mut recording = RecordingRenderer::default();
        for scale in [0.5, 1.0, 2.0, 4.0, 0.5] {
            let window = window_geometry(
                ImageSize {
                    width: 64,
                    height: 32,
                },
                &view,
                Point {
                    x: -200.0,
                    y: 100.0,
                },
                scale,
            )
            .unwrap();
            recording.draw(window, &view, Some(crop));
            let (recorded_window, surface, render) = recording.frames.last().unwrap();
            assert_eq!(*recorded_window, window);
            assert_eq!(render.source, NormRect::default());
            assert_eq!(render.opacity, view.opacity);
            let draw = surface.drawing_transform(render.transform);
            let visual = surface.visual_transform();
            for point in [
                Point { x: 0.0, y: 0.0 },
                Point { x: 1.0, y: 1.0 },
                Point {
                    x: crop.left,
                    y: crop.top,
                },
                Point {
                    x: crop.right,
                    y: crop.bottom,
                },
            ] {
                let expected = render.transform.map(point);
                let displayed = visual.map(draw.map(point));
                assert!((displayed.x - expected.x).abs() < 1e-12);
                assert!((displayed.y - expected.y).abs() < 1e-12);
            }
            let frame = render.frame.unwrap();
            let shaded: f64 = render
                .shade
                .iter()
                .map(|rect| rect.width * rect.height)
                .sum();
            assert_eq!(
                shaded + frame.width * frame.height,
                window.rect.width * window.rect.height
            );
        }
        assert_eq!(recording.frames.len(), 5);
        assert_eq!(recording.allocations, [(16, 32), (32, 64), (16, 32)]);
        assert_eq!(recording.frames[2].1.visual_transform().m11, 2.0);
        assert_eq!(recording.frames[3].1.visual_transform().m11, 4.0);
        assert_eq!(recording.frames[4].1.visual_transform().m11, 1.0);
    }

    #[test]
    fn render_plan_matches_geometry_for_every_rotation_and_source_axis_flip() {
        let size = ImageSize {
            width: 800,
            height: 600,
        };
        let crop = NormRect {
            left: 0.125,
            top: 0.25,
            right: 0.75,
            bottom: 0.875,
        };
        for rotation in [
            Rotation90::Deg0,
            Rotation90::Deg90,
            Rotation90::Deg180,
            Rotation90::Deg270,
        ] {
            for (flip_h, flip_v) in [(false, false), (true, false), (false, true), (true, true)] {
                let view = ItemView {
                    rotation,
                    flip_h,
                    flip_v,
                    crop,
                    ..ItemView::default()
                };
                let full = transformed_bounds(
                    size,
                    &ItemView {
                        crop: NormRect::default(),
                        ..view.clone()
                    },
                )
                .unwrap();
                let expected = transformed_bounds(size, &view).unwrap();
                let plan =
                    render_plan(&view, Some(crop), full.width as u32, full.height as u32).unwrap();
                assert_eq!(plan.frame, Some(expected));
                assert_eq!(plan.source, NormRect::default());
                let editor = WindowGeometry {
                    rect: full,
                    scale: 1.0,
                };
                for original in [
                    Point { x: 0.125, y: 0.25 },
                    Point { x: 0.75, y: 0.875 },
                    Point { x: 0.25, y: 0.5 },
                ] {
                    let mapped = plan.transform.map(original);
                    let back = source_point(editor, &view, mapped);
                    assert!((back.x - original.x).abs() < 1e-12);
                    assert!((back.y - original.y).abs() < 1e-12);
                }
                let area: f64 = plan.shade.iter().map(|r| r.width * r.height).sum();
                assert_eq!(
                    area + expected.width * expected.height,
                    full.width * full.height
                );
                let normal = render_plan(&view, None, 500, 375).unwrap();
                assert_eq!(normal.source, crop);
                for p in [
                    Point { x: 0.0, y: 0.0 },
                    Point { x: 1.0, y: 0.0 },
                    Point { x: 0.0, y: 1.0 },
                    Point { x: 1.0, y: 1.0 },
                ] {
                    let mapped = normal.transform.map(p);
                    assert!(mapped.x == 0.0 || mapped.x == 500.0);
                    assert!(mapped.y == 0.0 || mapped.y == 375.0);
                }
            }
        }
    }

    #[test]
    fn render_plan_preserves_crop_opacity_and_unrounded_source_bounds() {
        let view = ItemView {
            crop: NormRect {
                left: 0.1,
                top: 0.2,
                right: 0.7,
                bottom: 0.8,
            },
            opacity: 0.35,
            ..ItemView::default()
        };
        let plan = render_plan(&view, None, 713, 997).unwrap();
        assert_eq!(plan.opacity, 0.35);
        assert_eq!(plan.source, view.crop);
        assert!(plan.frame.is_none() && plan.shade.is_empty());
        assert!(render_plan(&view, None, 0, 1).is_none());
        assert!(
            render_plan(
                &view,
                Some(NormRect {
                    left: f64::NAN,
                    ..NormRect::default()
                }),
                1,
                1
            )
            .is_none()
        );
    }

    #[test]
    fn render_plan_loading_has_no_error_label() {
        assert_eq!(placeholder_text(MaterialStatus::Loading), None);
        assert_eq!(
            placeholder_text(MaterialStatus::Failed),
            Some("画像を読めません")
        );
        assert_eq!(
            placeholder_text(MaterialStatus::OverBudget),
            Some("画像が多すぎます")
        );
    }
}
