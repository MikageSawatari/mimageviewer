//! Physical-pixel geometry only. Saved `Placement` is never mutated here.
use super::model::{ItemView, NormRect, Rotation90};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn is_valid(self) -> bool {
        [
            self.x,
            self.y,
            self.width,
            self.height,
            self.x + self.width,
            self.y + self.height,
        ]
        .iter()
        .all(|v| v.is_finite())
            && self.width > 0.0
            && self.height > 0.0
    }

    pub fn overlaps(self, other: Self) -> bool {
        self.x < other.x + other.width
            && other.x < self.x + self.width
            && self.y < other.y + other.height
            && other.y < self.y + self.height
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ImageSize {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WindowGeometry {
    pub rect: Rect,
    /// Physical pixels per source pixel, independent of monitor DPI.
    pub scale: f64,
}

impl WindowGeometry {
    pub fn is_valid(self) -> bool {
        self.rect.is_valid() && self.scale.is_finite() && self.scale > 0.0
    }
}

/// One transform convention for all geometry: flip in source-image axes first,
/// then rotate clockwise. Crop coordinates always remain in untransformed axes.
pub(crate) fn transformed_bounds(size: ImageSize, view: &ItemView) -> Option<Rect> {
    if size.width == 0 || size.height == 0 || !view.is_valid() {
        return None;
    }
    let NormRect {
        mut left,
        mut top,
        mut right,
        mut bottom,
    } = view.crop;
    if view.flip_h {
        (left, right) = (1.0 - right, 1.0 - left);
    }
    if view.flip_v {
        (top, bottom) = (1.0 - bottom, 1.0 - top);
    }
    let w = f64::from(size.width);
    let h = f64::from(size.height);
    let (x, y, width, height) = (left * w, top * h, (right - left) * w, (bottom - top) * h);
    let rect = match view.rotation {
        Rotation90::Deg0 => Rect {
            x,
            y,
            width,
            height,
        },
        Rotation90::Deg90 => Rect {
            x: h - y - height,
            y: x,
            width: height,
            height: width,
        },
        Rotation90::Deg180 => Rect {
            x: w - x - width,
            y: h - y - height,
            width,
            height,
        },
        Rotation90::Deg270 => Rect {
            x: y,
            y: w - x - width,
            width: height,
            height: width,
        },
    };
    Some(rect)
}

pub(crate) fn window_geometry(
    size: ImageSize,
    view: &ItemView,
    origin: Point,
    scale: f64,
) -> Option<WindowGeometry> {
    let bounds = transformed_bounds(size, view)?;
    let geometry = WindowGeometry {
        rect: Rect {
            x: origin.x,
            y: origin.y,
            width: bounds.width * scale,
            height: bounds.height * scale,
        },
        scale,
    };
    geometry.is_valid().then_some(geometry)
}

/// The work area must have been captured on the cursor's monitor at acceptance.
pub(crate) fn initial_placement(
    size: ImageSize,
    view: &ItemView,
    work: Rect,
) -> Option<WindowGeometry> {
    if !work.is_valid() {
        return None;
    }
    let bounds = transformed_bounds(size, view)?;
    let scale = (work.width / (3.0 * bounds.width))
        .min(work.height / (3.0 * bounds.height))
        .min(1.0);
    window_geometry(
        size,
        view,
        Point {
            x: work.x + (work.width - bounds.width * scale) / 2.0,
            y: work.y + (work.height - bounds.height * scale) / 2.0,
        },
        scale,
    )
}

/// Keep the source point under `cursor` at the same screen position.
pub(crate) fn zoom_at(window: WindowGeometry, cursor: Point, scale: f64) -> Option<WindowGeometry> {
    if !window.is_valid() || !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let ratio = scale / window.scale;
    let geometry = WindowGeometry {
        rect: Rect {
            x: cursor.x - (cursor.x - window.rect.x) * ratio,
            y: cursor.y - (cursor.y - window.rect.y) * ratio,
            width: window.rect.width * ratio,
            height: window.rect.height * ratio,
        },
        scale,
    };
    geometry.is_valid().then_some(geometry)
}

pub(crate) fn wheel_zoom(
    window: WindowGeometry,
    cursor: Point,
    notches: f64,
) -> Option<WindowGeometry> {
    zoom_at(window, cursor, window.scale * 1.1_f64.powf(notches))
}

/// Middle click also resets opacity; callers commit both changes together.
pub(crate) fn actual_size(window: WindowGeometry, cursor: Point) -> Option<(WindowGeometry, f32)> {
    Some((zoom_at(window, cursor, 1.0)?, 1.0))
}

pub(crate) fn wheel_opacity(opacity: f32, notches: i32) -> f32 {
    // Integer twentieths avoid accumulating floating-point wheel drift.
    ((opacity * 20.0).round() as i64 + i64::from(notches)).clamp(2, 20) as f32 / 20.0
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CropSession {
    pub original: WindowGeometry,
    pub editor: WindowGeometry,
    pub original_view: ItemView,
    pub size: ImageSize,
}

fn fit_origin(rect: Rect, work: Rect) -> Rect {
    Rect {
        x: rect
            .x
            .clamp(work.x, work.x + (work.width - rect.width).max(0.0)),
        y: rect
            .y
            .clamp(work.y, work.y + (work.height - rect.height).max(0.0)),
        ..rect
    }
}

pub(crate) fn enter_crop(
    size: ImageSize,
    view: &ItemView,
    window: WindowGeometry,
    work: Rect,
) -> Option<CropSession> {
    if !work.is_valid() || !window.is_valid() {
        return None;
    }
    let crop = transformed_bounds(size, view)?;
    let full_view = ItemView {
        crop: NormRect::default(),
        ..view.clone()
    };
    let full = transformed_bounds(size, &full_view)?;
    let scale = window
        .scale
        .min(work.width / full.width)
        .min(work.height / full.height);
    // Anchor the old crop's transformed upper-left corner. When the full image
    // cannot fit at that origin, containment takes precedence and shifts it.
    let mut editor = window_geometry(
        size,
        &full_view,
        Point {
            x: window.rect.x - crop.x * scale,
            y: window.rect.y - crop.y * scale,
        },
        scale,
    )?;
    editor.rect = fit_origin(editor.rect, work);
    Some(CropSession {
        original: window,
        editor,
        original_view: view.clone(),
        size,
    })
}

pub(crate) fn commit_crop(session: &CropSession, crop: NormRect) -> Option<WindowGeometry> {
    let view = ItemView {
        crop,
        ..session.original_view.clone()
    };
    let bounds = transformed_bounds(session.size, &view)?;
    // Preserve the new frame's transformed upper-left screen position while
    // restoring the pre-edit scale (both edges cannot stay fixed if it grew).
    window_geometry(
        session.size,
        &view,
        Point {
            x: session.editor.rect.x + bounds.x * session.editor.scale,
            y: session.editor.rect.y + bounds.y * session.editor.scale,
        },
        session.original.scale,
    )
}

pub(crate) fn cancel_crop(session: &CropSession) -> WindowGeometry {
    session.original
}

/// Returns a temporary geometry only when no work area overlaps the saved rect.
pub(crate) fn relocate_offscreen(
    saved: WindowGeometry,
    work_areas: &[Rect],
    primary: Rect,
) -> Option<WindowGeometry> {
    if !saved.is_valid()
        || !primary.is_valid()
        || work_areas
            .iter()
            .any(|r| r.is_valid() && saved.rect.overlaps(*r))
    {
        return None;
    }
    let ratio = (primary.width / saved.rect.width)
        .min(primary.height / saved.rect.height)
        .min(1.0);
    Some(WindowGeometry {
        rect: Rect {
            x: primary.x + (primary.width - saved.rect.width * ratio) / 2.0,
            y: primary.y + (primary.height - saved.rect.height * ratio) / 2.0,
            width: saved.rect.width * ratio,
            height: saved.rect.height * ratio,
        },
        scale: saved.scale * ratio,
    })
}

/// Adopt the OS rectangle exactly. Its width determines scale; height can differ
/// by a rounding pixel. No persistence takes place until a user commits a move.
pub(crate) fn dpi_changed(
    size: ImageSize,
    view: &ItemView,
    suggested: Rect,
) -> Option<WindowGeometry> {
    if !suggested.is_valid() {
        return None;
    }
    let bounds = transformed_bounds(size, view)?;
    Some(WindowGeometry {
        rect: suggested,
        scale: suggested.width / bounds.width,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-8, "{a} != {b}");
    }
    fn size() -> ImageSize {
        ImageSize {
            width: 800,
            height: 400,
        }
    }
    fn work() -> Rect {
        Rect {
            x: -100.0,
            y: 0.0,
            width: 1200.0,
            height: 900.0,
        }
    }
    fn window() -> WindowGeometry {
        window_geometry(
            size(),
            &ItemView::default(),
            Point { x: 100.0, y: 200.0 },
            0.5,
        )
        .unwrap()
    }

    #[test]
    fn quarter_turns_swap_dimensions_and_flips_precede_rotation() {
        for rotation in [
            Rotation90::Deg0,
            Rotation90::Deg90,
            Rotation90::Deg180,
            Rotation90::Deg270,
        ] {
            let view = ItemView {
                rotation,
                ..ItemView::default()
            };
            let bounds = transformed_bounds(size(), &view).unwrap();
            let swapped = matches!(rotation, Rotation90::Deg90 | Rotation90::Deg270);
            assert_eq!(
                (bounds.width, bounds.height),
                if swapped {
                    (400.0, 800.0)
                } else {
                    (800.0, 400.0)
                }
            );
        }
        let view = ItemView {
            flip_h: true,
            rotation: Rotation90::Deg90,
            crop: NormRect {
                left: 0.0,
                top: 0.0,
                right: 0.25,
                bottom: 0.5,
            },
            ..ItemView::default()
        };
        assert_eq!(
            transformed_bounds(size(), &view).unwrap(),
            Rect {
                x: 200.0,
                y: 600.0,
                width: 200.0,
                height: 200.0
            }
        );
    }

    #[test]
    fn initial_size_fits_one_third_and_never_upscales() {
        let placed = initial_placement(size(), &ItemView::default(), work()).unwrap();
        near(placed.rect.width, 400.0);
        near(placed.rect.x + placed.rect.width / 2.0, 500.0);
        near(placed.rect.y + placed.rect.height / 2.0, 450.0);
        let small = initial_placement(
            ImageSize {
                width: 20,
                height: 30,
            },
            &ItemView::default(),
            work(),
        )
        .unwrap();
        assert_eq!(small.scale, 1.0);
    }

    #[test]
    fn wheel_preserves_cursor_source_point_and_middle_resets_scale_and_opacity() {
        let before = window();
        let cursor = Point { x: 240.0, y: 270.0 };
        let after = wheel_zoom(before, cursor, 1.0).unwrap();
        near(after.scale, 0.55);
        near(
            (cursor.x - before.rect.x) / before.scale,
            (cursor.x - after.rect.x) / after.scale,
        );
        near(
            (cursor.y - before.rect.y) / before.scale,
            (cursor.y - after.rect.y) / after.scale,
        );
        let restored = wheel_zoom(after, cursor, -1.0).unwrap();
        near(restored.rect.x, before.rect.x);
        assert_eq!(actual_size(after, cursor).unwrap().0.scale, 1.0);
        assert_eq!(actual_size(after, cursor).unwrap().1, 1.0);
        assert_eq!(wheel_opacity(0.5, 1), 0.55);
        assert_eq!(wheel_opacity(0.1, -1), 0.1);
        assert_eq!(wheel_opacity(1.0, i32::MAX), 1.0);
    }

    #[test]
    fn crop_entry_preserves_frame_and_cancel_restores_original() {
        let view = ItemView {
            crop: NormRect {
                left: 0.25,
                top: 0.25,
                right: 0.75,
                bottom: 0.75,
            },
            ..ItemView::default()
        };
        let before = window_geometry(size(), &view, Point { x: 300.0, y: 300.0 }, 0.5).unwrap();
        let session = enter_crop(size(), &view, before, work()).unwrap();
        let bounds = transformed_bounds(size(), &view).unwrap();
        near(
            session.editor.rect.x + bounds.x * session.editor.scale,
            before.rect.x,
        );
        near(
            session.editor.rect.y + bounds.y * session.editor.scale,
            before.rect.y,
        );
        assert_eq!(cancel_crop(&session), before);
    }

    #[test]
    fn crop_commit_preserves_frame_origin_and_restores_scale_for_all_transforms() {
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
                let before =
                    window_geometry(size(), &view, Point { x: 50.0, y: 40.0 }, 4.0).unwrap();
                let session = enter_crop(size(), &view, before, work()).unwrap();
                assert!(session.editor.scale < before.scale);
                let crop = NormRect {
                    left: 0.125,
                    top: 0.25,
                    right: 0.75,
                    bottom: 1.0,
                };
                let bounds = transformed_bounds(size(), &ItemView { crop, ..view }).unwrap();
                let after = commit_crop(&session, crop).unwrap();
                near(
                    after.rect.x,
                    session.editor.rect.x + bounds.x * session.editor.scale,
                );
                near(
                    after.rect.y,
                    session.editor.rect.y + bounds.y * session.editor.scale,
                );
                assert_eq!(after.scale, 4.0);
                assert!(session.editor.rect.width <= work().width + 1e-8);
                assert!(session.editor.rect.height <= work().height + 1e-8);
            }
        }
    }

    #[test]
    fn offscreen_relocation_is_temporary_and_partial_overlap_stays() {
        let saved = WindowGeometry {
            rect: Rect {
                x: 3000.0,
                y: -500.0,
                width: 2400.0,
                height: 1200.0,
            },
            scale: 3.0,
        };
        let temporary = relocate_offscreen(saved, &[work()], work()).unwrap();
        assert_eq!(saved.rect.x, 3000.0);
        assert!(temporary.rect.width <= work().width);
        assert!(temporary.rect.height <= work().height);
        assert!(relocate_offscreen(window(), &[work()], work()).is_none());
        let partial = WindowGeometry {
            rect: Rect {
                x: 1099.0,
                ..window().rect
            },
            ..window()
        };
        assert!(relocate_offscreen(partial, &[work()], work()).is_none());
    }

    #[test]
    fn dpi_uses_exact_suggested_rect_and_rotated_crop_width() {
        let view = ItemView {
            rotation: Rotation90::Deg90,
            ..ItemView::default()
        };
        let suggested = Rect {
            x: -800.0,
            y: 50.0,
            width: 600.0,
            height: 1201.0,
        };
        let after = dpi_changed(size(), &view, suggested).unwrap();
        assert_eq!(after.rect, suggested);
        assert_eq!(after.scale, 1.5);
    }

    #[test]
    fn invalid_geometry_is_rejected() {
        assert!(
            wheel_zoom(
                window(),
                Point {
                    x: f64::NAN,
                    y: 0.0
                },
                1.0
            )
            .is_none()
        );
        assert!(
            window_geometry(size(), &ItemView::default(), Point { x: 0.0, y: 0.0 }, -1.0).is_none()
        );
        assert!(
            initial_placement(
                ImageSize {
                    width: 0,
                    height: 5
                },
                &ItemView::default(),
                work()
            )
            .is_none()
        );
        assert!(
            commit_crop(
                &enter_crop(size(), &ItemView::default(), window(), work()).unwrap(),
                NormRect {
                    right: 0.0,
                    ..NormRect::default()
                }
            )
            .is_none()
        );
    }
}
