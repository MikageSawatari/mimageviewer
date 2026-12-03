//! Native-free drawing coordinates. Window geometry remains owned by `geometry`.
use super::{
    display_materials::MaterialStatus,
    geometry::{Point, Rect},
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
    let frame = preview.map(|crop| {
        let corners = [
            orient(crop.left, crop.top),
            orient(crop.right, crop.top),
            orient(crop.left, crop.bottom),
            orient(crop.right, crop.bottom),
        ];
        let left = corners.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
        let top = corners.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
        let right = corners
            .iter()
            .map(|p| p.x)
            .fold(f64::NEG_INFINITY, f64::max);
        let bottom = corners
            .iter()
            .map(|p| p.y)
            .fold(f64::NEG_INFINITY, f64::max);
        Rect {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        }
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
    use super::*;
    use crate::ref_board::geometry::{ImageSize, WindowGeometry, source_point, transformed_bounds};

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
