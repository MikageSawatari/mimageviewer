//! Physical-pixel geometry only. Saved `Placement` is never mutated here.
use super::model::{ItemId, ItemView, NormRect, Rotation90};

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

/// Stable host order (normally z order). Geometry always describes the current
/// physical window, including a temporary crop editor or an active drag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ItemWindowGeometry {
    pub item: ItemId,
    pub window: WindowGeometry,
}

/// Physical inside-edge widths, acquired by the native ScreenSource for a DPI.
/// The reducer owns the resolved values; drawing reads that same projection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GripMetrics {
    pub x: f64,
    pub y: f64,
    pub corner: f64,
}

impl GripMetrics {
    pub fn from_system(dpi: u32, frame_x: i32, frame_y: i32, padding: i32) -> Option<Self> {
        if dpi == 0 || frame_x <= 0 || frame_y <= 0 || padding < 0 {
            return None;
        }
        Some(Self {
            x: f64::from(frame_x.checked_add(padding)?),
            y: f64::from(frame_y.checked_add(padding)?),
            corner: 16.0 * f64::from(dpi) / 96.0,
        })
    }

    /// Expected Windows resize frame (4 + 4 at 96 DPI). Used before a survey,
    /// by headless sources, and explicitly after a logged native query failure.
    pub fn assumed(dpi: u32) -> Self {
        let unit = f64::from(dpi.max(1)) / 96.0;
        Self {
            x: 8.0 * unit,
            y: 8.0 * unit,
            corner: 16.0 * unit,
        }
    }

    pub fn layout(self, rect: Rect) -> GripLayout {
        GripLayout {
            x: GripAxis::new(rect.width, self.x, self.corner),
            y: GripAxis::new(rect.height, self.y, self.corner),
        }
    }
}

/// Corner / middle handle / corner share each axis without overlapping.
/// The central third also reserves real integer mouse positions in small HWNDs,
/// instead of leaving only the fractional centre between two inclusive bands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GripLayout {
    pub x: GripAxis,
    pub y: GripAxis,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GripAxis {
    /// Painted near / middle / far intervals, all half-open. Touching ends
    /// belong to the interval on their right (bottom for the y axis).
    pub handles: [GripInterval; 3],
    extent: f64,
    corner: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GripInterval {
    pub start: f64,
    pub end: f64,
}

impl GripInterval {
    pub fn length(self) -> f64 {
        self.end - self.start
    }
}

impl GripAxis {
    fn new(extent: f64, edge: f64, corner: f64) -> Self {
        let edge = edge.min(extent / 3.0);
        let middle = (extent - edge) / 2.0;
        let far = extent - edge;
        Self {
            handles: [
                GripInterval {
                    start: 0.0,
                    end: edge.min(middle),
                },
                GripInterval {
                    start: middle,
                    end: (middle + edge).min(far),
                },
                GripInterval {
                    start: far,
                    end: extent,
                },
            ],
            extent,
            corner,
        }
    }
    fn near_edge(self, point: f64, origin: f64) -> bool {
        // Keep the inclusive OS boundary where there is a gap, but never
        // assign the middle handle's start to the near side.
        point <= origin + self.handles[0].end && point < origin + self.handles[1].start
    }
    fn far_edge(self, point: f64, origin: f64) -> bool {
        // In particular include the painted start at the one-third cap.
        point >= origin + self.handles[2].start
    }
    fn near_corner(self, point: f64, origin: f64) -> bool {
        point <= origin + self.corner && point < origin + self.handles[1].start
    }
    fn far_corner(self, point: f64, origin: f64) -> bool {
        // The middle handle excludes its end, so that end belongs to far.
        point >= origin + (self.extent - self.corner) && point >= origin + self.handles[1].end
    }
}

/// Physical hit regions, entirely inside the image window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Hit {
    Outside,
    #[default]
    Inside,
    Edge {
        left: bool,
        right: bool,
        top: bool,
        bottom: bool,
    },
}

pub(crate) fn hit_test(rect: Rect, point: Point, metrics: GripMetrics) -> Hit {
    if !rect.is_valid()
        || !point.x.is_finite()
        || !point.y.is_finite()
        || point.x < rect.x
        || point.y < rect.y
        || point.x > rect.x + rect.width
        || point.y > rect.y + rect.height
    {
        return Hit::Outside;
    }
    let layout = metrics.layout(rect);
    // Compare the same translated endpoints that crop_handles paints. Do not
    // subtract the origin and introduce a different rounding at shared ends.
    let mut left = layout.x.near_edge(point.x, rect.x);
    let mut right = !left && layout.x.far_edge(point.x, rect.x);
    let mut top = layout.y.near_edge(point.y, rect.y);
    let mut bottom = !top && layout.y.far_edge(point.y, rect.y);
    // L-shaped corners: length along each edge, never a 16x16 interior square.
    if top || bottom {
        left |= layout.x.near_corner(point.x, rect.x);
        right |= !left && layout.x.far_corner(point.x, rect.x);
    }
    if left || right {
        // Only an original vertical edge can extend a corner along y.
        if layout.x.near_edge(point.x, rect.x) || layout.x.far_edge(point.x, rect.x) {
            top |= layout.y.near_corner(point.y, rect.y);
            bottom |= !top && layout.y.far_corner(point.y, rect.y);
        }
    }
    if left || right || top || bottom {
        Hit::Edge {
            left,
            right,
            top,
            bottom,
        }
    } else {
        Hit::Inside
    }
}

/// Keep the opposite edge/corner fixed and preserve the source aspect ratio.
pub(crate) fn resize_from(
    window: WindowGeometry,
    anchor: Point,
    point: Point,
    hit: Hit,
) -> Option<WindowGeometry> {
    if !window.is_valid()
        || ![anchor.x, anchor.y, point.x, point.y]
            .iter()
            .all(|value| value.is_finite())
    {
        return None;
    }
    let Hit::Edge {
        left,
        right,
        top,
        bottom,
    } = hit
    else {
        return None;
    };
    let dx = point.x - anchor.x;
    let dy = point.y - anchor.y;
    let rx = if left {
        1.0 - dx / window.rect.width
    } else {
        1.0 + dx / window.rect.width
    };
    let ry = if top {
        1.0 - dy / window.rect.height
    } else {
        1.0 + dy / window.rect.height
    };
    let ratio = if (left || right) && (top || bottom) {
        if (rx - 1.0).abs() >= (ry - 1.0).abs() {
            rx
        } else {
            ry
        }
    } else if left || right {
        rx
    } else {
        ry
    };
    let ratio = ratio.max(1.0 / window.rect.width.min(window.rect.height));
    let rect = Rect {
        x: if left {
            window.rect.x + window.rect.width * (1.0 - ratio)
        } else {
            window.rect.x
        },
        y: if top {
            window.rect.y + window.rect.height * (1.0 - ratio)
        } else {
            window.rect.y
        },
        width: window.rect.width * ratio,
        height: window.rect.height * ratio,
    };
    let result = WindowGeometry {
        rect,
        scale: window.scale * ratio,
    };
    result.is_valid().then_some(result)
}

/// Invert the full-image preview transform; crop bounds stay in source axes.
pub(crate) fn source_point(editor: WindowGeometry, view: &ItemView, point: Point) -> Point {
    // C editing selects a position inside the source, rather than a delta.
    let x = ((point.x - editor.rect.x) / editor.rect.width).clamp(0.0, 1.0);
    let y = ((point.y - editor.rect.y) / editor.rect.height).clamp(0.0, 1.0);
    source_axes(view, x, y)
}

/// Preserve displacement outside the image too (e.g. an anchor rebased by DPI).
/// Ctrl edge resizing clamps the resulting crop, not these inverse coordinates.
fn source_point_unclamped(editor: WindowGeometry, view: &ItemView, point: Point) -> Point {
    let x = (point.x - editor.rect.x) / editor.rect.width;
    let y = (point.y - editor.rect.y) / editor.rect.height;
    source_axes(view, x, y)
}

fn source_axes(view: &ItemView, x: f64, y: f64) -> Point {
    let (mut x, mut y) = match view.rotation {
        Rotation90::Deg0 => (x, y),
        Rotation90::Deg90 => (y, 1.0 - x),
        Rotation90::Deg180 => (1.0 - x, 1.0 - y),
        Rotation90::Deg270 => (1.0 - y, x),
    };
    if view.flip_h {
        x = 1.0 - x;
    }
    if view.flip_v {
        y = 1.0 - y;
    }
    Point { x, y }
}

pub(crate) fn crop_frame(session: &CropSession, crop: NormRect) -> Option<Rect> {
    let bounds = transformed_bounds(
        session.size,
        &ItemView {
            crop,
            ..session.original_view.clone()
        },
    )?;
    Some(Rect {
        x: session.editor.rect.x + bounds.x * session.editor.scale,
        y: session.editor.rect.y + bounds.y * session.editor.scale,
        width: bounds.width * session.editor.scale,
        height: bounds.height * session.editor.scale,
    })
}

/// Map selected screen edges into the unrotated source axes.
pub(crate) fn source_hit(view: &ItemView, hit: Hit) -> Hit {
    let Hit::Edge {
        left: l,
        right: r,
        top: t,
        bottom: b,
    } = hit
    else {
        return hit;
    };
    let (mut l, mut r, mut t, mut b) = match view.rotation {
        Rotation90::Deg0 => (l, r, t, b),
        Rotation90::Deg90 => (t, b, r, l),
        Rotation90::Deg180 => (r, l, b, t),
        Rotation90::Deg270 => (b, t, l, r),
    };
    if view.flip_h {
        std::mem::swap(&mut l, &mut r);
    }
    if view.flip_v {
        std::mem::swap(&mut t, &mut b);
    }
    Hit::Edge {
        left: l,
        right: r,
        top: t,
        bottom: b,
    }
}

/// Shared by the full-image editor and Ctrl edge resizing. Points/hit are in
/// source axes. The caller supplies its minimum; no window-only enlargement.
pub(crate) fn drag_crop(
    before: NormRect,
    anchor: Point,
    point: Point,
    hit: Hit,
    minimum: Point,
) -> NormRect {
    let dx = point.x - anchor.x;
    let dy = point.y - anchor.y;
    if dx == 0.0 && dy == 0.0 {
        return before;
    }
    let mut crop = before;
    let mx = minimum.x.min(before.right - before.left);
    let my = minimum.y.min(before.bottom - before.top);
    match hit {
        Hit::Inside => {
            let dx = dx.clamp(-crop.left, 1.0 - crop.right);
            let dy = dy.clamp(-crop.top, 1.0 - crop.bottom);
            crop.left += dx;
            crop.right += dx;
            crop.top += dy;
            crop.bottom += dy;
        }
        Hit::Outside => {
            crop = NormRect {
                left: point.x.min(anchor.x),
                right: point.x.max(anchor.x),
                top: point.y.min(anchor.y),
                bottom: point.y.max(anchor.y),
            };
        }
        Hit::Edge {
            left,
            right,
            top,
            bottom,
        } => {
            if left {
                crop.left = (crop.left + dx).clamp(0.0, (crop.right - mx).max(0.0));
            }
            if right {
                crop.right = (crop.right + dx).clamp((crop.left + mx).min(1.0), 1.0);
            }
            if top {
                crop.top = (crop.top + dy).clamp(0.0, (crop.bottom - my).max(0.0));
            }
            if bottom {
                crop.bottom = (crop.bottom + dy).clamp((crop.top + my).min(1.0), 1.0);
            }
        }
    }
    crop
}

/// Keep the source image fixed in screen space. The opposite edge and physical
/// scale are invariant within one DPI segment, including already-cropped input.
pub(crate) fn edge_crop_from(
    size: ImageSize,
    view: &ItemView,
    window: WindowGeometry,
    anchor: Point,
    point: Point,
    hit: Hit,
) -> Option<(NormRect, WindowGeometry)> {
    if ![anchor.x, anchor.y, point.x, point.y]
        .iter()
        .all(|v| v.is_finite())
    {
        return None;
    }
    let full = reset_crop(size, view, window)?;
    let crop = drag_crop(
        view.crop,
        source_point_unclamped(full, view, anchor),
        source_point_unclamped(full, view, point),
        source_hit(view, hit),
        Point {
            x: (1.0 / f64::from(size.width))
                .max(1.0 / (f64::from(size.width) * window.scale))
                .min(1.0),
            y: (1.0 / f64::from(size.height))
                .max(1.0 / (f64::from(size.height) * window.scale))
                .min(1.0),
        },
    );
    let before = transformed_bounds(size, view)?;
    let next = ItemView {
        crop,
        ..view.clone()
    };
    let after = transformed_bounds(size, &next)?;
    let window = window_geometry(
        size,
        &next,
        Point {
            x: window.rect.x + (after.x - before.x) * window.scale,
            y: window.rect.y + (after.y - before.y) * window.scale,
        },
        window.scale,
    )?;
    Some((crop, window))
}

/// The single offscreen predicate for status, menu counts and recall targets.
/// Enough width AND height must overlap the SAME monitor's work area.
pub(crate) fn is_offscreen(window: Rect, monitors: &[(Rect, u32)]) -> bool {
    !window.is_valid()
        || !monitors.iter().any(|(work, dpi)| {
            if !work.is_valid() || *dpi == 0 {
                return false;
            }
            let minimum = 48.0 * f64::from(*dpi) / 96.0;
            let width = ((window.x + window.width).min(work.x + work.width) - window.x.max(work.x))
                .max(0.0);
            let height = ((window.y + window.height).min(work.y + work.height)
                - window.y.max(work.y))
            .max(0.0);
            width >= minimum.min(window.width) && height >= minimum.min(window.height)
        })
}

/// User-confirmed recall/gather placement, never an automatic restore override.
/// Keep scale unless too large; stagger by 24 logical px and wrap after 16
/// positions, clamping offsets so even oversized windows stay inside the work area.
pub(crate) fn arrange_windows(
    windows: &[ItemWindowGeometry],
    work: Rect,
    dpi: u32,
) -> Option<Vec<ItemWindowGeometry>> {
    if !work.is_valid() || dpi == 0 {
        return None;
    }
    let step = 24.0 * f64::from(dpi) / 96.0;
    windows
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let before = entry.window;
            if !before.is_valid() {
                return None;
            }
            let ratio = (work.width / before.rect.width)
                .min(work.height / before.rect.height)
                .min(1.0);
            let width = before.rect.width * ratio;
            let height = before.rect.height * ratio;
            let offset = (index % 16) as f64 * step;
            let window = WindowGeometry {
                rect: Rect {
                    x: work.x + offset.min((work.width - width).max(0.0)),
                    y: work.y + offset.min((work.height - height).max(0.0)),
                    width,
                    height,
                },
                scale: before.scale * ratio,
            };
            window.is_valid().then_some(ItemWindowGeometry {
                item: entry.item,
                window,
            })
        })
        .collect()
}

/// One transform convention for all geometry: flip in source-image axes first,
/// then rotate clockwise. Crop coordinates always remain in untransformed axes.
pub(crate) fn transformed_bounds(size: ImageSize, view: &ItemView) -> Option<Rect> {
    if size.width == 0 || size.height == 0 || !view.is_valid() {
        return None;
    }
    let NormRect {
        left,
        top,
        right,
        bottom,
    } = view.crop;
    let w = f64::from(size.width);
    let h = f64::from(size.height);
    // Measure before reflecting: 1-right and 1-left can round to the same
    // value for a tiny crop. Keep both possible origins so rotation does not
    // reintroduce the same cancellation by subtracting a tiny width from w.
    let width = (right - left) * w;
    let height = (bottom - top) * h;
    let (x, opposite_x) = if view.flip_h {
        ((1.0 - right) * w, left * w)
    } else {
        (left * w, (1.0 - right) * w)
    };
    let (y, opposite_y) = if view.flip_v {
        ((1.0 - bottom) * h, top * h)
    } else {
        (top * h, (1.0 - bottom) * h)
    };
    let rect = match view.rotation {
        Rotation90::Deg0 => Rect {
            x,
            y,
            width,
            height,
        },
        Rotation90::Deg90 => Rect {
            x: opposite_y,
            y: x,
            width: height,
            height: width,
        },
        Rotation90::Deg180 => Rect {
            x: opposite_x,
            y: opposite_y,
            width,
            height,
        },
        Rotation90::Deg270 => Rect {
            x: y,
            y: opposite_x,
            width: height,
            height: width,
        },
    };
    rect.is_valid().then_some(rect)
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

/// Fit the complete saved window AFTER the caller has staggered its origin.
/// Integer work-area margins also survive rounding the persisted x/y and HWND
/// client dimensions. Window size always comes from window_geometry.
pub(crate) fn clamp_initial_placement(
    size: ImageSize,
    view: &ItemView,
    point: Point,
    scale: f64,
    work: Rect,
) -> Option<WindowGeometry> {
    if !work.is_valid()
        || !point.x.is_finite()
        || !point.y.is_finite()
        || !scale.is_finite()
        || scale <= 0.0
    {
        return None;
    }
    let left = work.x.ceil();
    let top = work.y.ceil();
    let width = (work.x + work.width).floor() - left;
    let height = (work.y + work.height).floor() - top;
    if width < 1.0 || height < 1.0 {
        return None;
    }
    let bounds = transformed_bounds(size, view)?;
    let fitted = scale.min(width / bounds.width).min(height / bounds.height);
    let mut window = window_geometry(size, view, point, fitted)?;
    if window.rect.width.ceil() > width || window.rect.height.ceil() > height {
        // Keep a division/multiplication rounding bit from demanding one extra
        // physical pixel at an exactly fitted monitor edge.
        window = window_geometry(size, view, point, fitted.next_down())?;
    }
    window.rect.x = point
        .x
        .round()
        .clamp(left, left + (width - window.rect.width.ceil()).max(0.0));
    window.rect.y = point
        .y
        .round()
        .clamp(top, top + (height - window.rect.height.ceil()).max(0.0));
    Some(window)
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

/// Largest scale that fits the full image while keeping the old crop's screen
/// upper-left fixed. A zero/outside margin can make any positive scale impossible.
fn anchored_crop_scale(crop: Rect, full: Rect, window: WindowGeometry, work: Rect) -> Option<f64> {
    let mut scale = window.scale;
    for (available, extent) in [
        (window.rect.x - work.x, crop.x),
        (work.x + work.width - window.rect.x, full.width - crop.x),
        (window.rect.y - work.y, crop.y),
        (work.y + work.height - window.rect.y, full.height - crop.y),
    ] {
        if available < 0.0 {
            return None;
        }
        if extent > 0.0 {
            scale = scale.min(available / extent);
        }
    }
    (scale.is_finite() && scale > 0.0).then_some(scale)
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
    let anchored = anchored_crop_scale(crop, full, window, work);
    let scale = anchored.unwrap_or_else(|| {
        window
            .scale
            .min(work.width / full.width)
            .min(work.height / full.height)
    });
    // Try reducing scale at the fixed frame origin before moving any pixels.
    let mut editor = window_geometry(
        size,
        &full_view,
        Point {
            x: window.rect.x - crop.x * scale,
            y: window.rect.y - crop.y * scale,
        },
        scale,
    )?;
    if anchored.is_none() {
        editor.rect = fit_origin(editor.rect, work);
    }
    if !editor.is_valid() {
        return None;
    }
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

/// Undo the crop at the current scale, keeping its previously visible region
/// at the same screen position inside the full image. Unlike enter_crop this
/// is a committed view edit: do not fit or clamp it into a monitor work area.
pub(crate) fn reset_crop(
    size: ImageSize,
    view: &ItemView,
    window: WindowGeometry,
) -> Option<WindowGeometry> {
    if !window.is_valid() {
        return None;
    }
    let bounds = transformed_bounds(size, view)?;
    let full_view = ItemView {
        crop: NormRect::default(),
        ..view.clone()
    };
    window_geometry(
        size,
        &full_view,
        Point {
            x: window.rect.x - bounds.x * window.scale,
            y: window.rect.y - bounds.y * window.scale,
        },
        window.scale,
    )
}

pub(crate) fn cancel_crop(session: &CropSession) -> WindowGeometry {
    session.original
}

/// The OS suggestion scales the full preview (possibly fitted down for editing).
/// Keep the original crop's upper-left at its suggested preview position, but
/// restore the pre-edit scale multiplied by the monitor DPI ratio. The normal
/// window's dimensions always come from window_geometry and the original view.
pub(crate) fn cancel_crop_for_dpi(
    session: &CropSession,
    suggested: Rect,
    old_dpi: u32,
    new_dpi: u32,
) -> Option<WindowGeometry> {
    if !suggested.is_valid() || old_dpi == 0 || new_dpi == 0 {
        return None;
    }
    let crop = transformed_bounds(session.size, &session.original_view)?;
    let full = transformed_bounds(
        session.size,
        &ItemView {
            crop: NormRect::default(),
            ..session.original_view.clone()
        },
    )?;
    window_geometry(
        session.size,
        &session.original_view,
        Point {
            x: suggested.x + crop.x / full.width * suggested.width,
            y: suggested.y + crop.y / full.height * suggested.height,
        },
        session.original.scale * (f64::from(new_dpi) / f64::from(old_dpi)),
    )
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
    let geometry = WindowGeometry {
        rect: suggested,
        scale: suggested.width / bounds.width,
    };
    geometry.is_valid().then_some(geometry)
}

#[cfg(test)]
mod tests {
    #[test]
    fn grip_layout_assigns_touching_boundaries_to_middle_then_far() {
        let edge = |left, right, top, bottom| Hit::Edge {
            left,
            right,
            top,
            bottom,
        };
        for (dpi, extent) in [(96, 18.0), (144, 36.0)] {
            let rect = Rect {
                x: -100.0,
                y: 200.0,
                width: extent,
                height: extent,
            };
            let metrics = GripMetrics::assumed(dpi);
            let unit = extent / 18.0;
            for (x, y, expected) in [
                (6.0, 9.0, Hit::Inside),
                (9.0, 6.0, Hit::Inside),
                (12.0, 9.0, edge(false, true, false, false)),
                (9.0, 12.0, edge(false, false, false, true)),
                (6.0, 3.0, edge(false, false, true, false)),
                (11.0, 3.0, edge(false, false, true, false)),
                (12.0, 3.0, edge(false, true, true, false)),
                (3.0, 6.0, edge(true, false, false, false)),
                (3.0, 11.0, edge(true, false, false, false)),
                (3.0, 12.0, edge(true, false, false, true)),
            ] {
                assert_eq!(
                    hit_test(
                        rect,
                        Point {
                            x: rect.x + x * unit,
                            y: rect.y + y * unit
                        },
                        metrics
                    ),
                    expected
                );
            }
            let axis = metrics.layout(rect).x;
            assert_eq!(axis.handles[0].end, axis.handles[1].start);
            assert_eq!(axis.handles[1].end, axis.handles[2].start);
        }
        // The reported anisotropic case: the right corner's first pixel is 20.
        let rect = Rect {
            x: 100.0,
            y: -100.0,
            width: 30.0,
            height: 40.0,
        };
        let metrics = GripMetrics::from_system(96, 6, 4, 4).unwrap();
        assert_eq!(
            hit_test(
                rect,
                Point {
                    x: 120.0,
                    y: -100.0
                },
                metrics
            ),
            edge(false, true, true, false)
        );
    }

    #[test]
    fn small_grip_layout_reserves_integer_move_pixels_between_edge_bands() {
        for (dpi, extent) in [(96, 17), (144, 25)] {
            let rect = Rect {
                x: -100.0,
                y: 200.0,
                width: extent.into(),
                height: extent.into(),
            };
            let metrics = GripMetrics::assumed(dpi);
            let mut inside = Vec::new();
            for y in 0..extent {
                for x in 0..extent {
                    let point = Point {
                        x: rect.x + f64::from(x),
                        y: rect.y + f64::from(y),
                    };
                    if hit_test(rect, point, metrics) == Hit::Inside {
                        inside.push((x, y));
                    }
                }
            }
            assert!(inside.contains(&(extent / 2, extent / 2)));
            assert!(inside.len() > 1, "reserve an area, not a fractional centre");
        }
    }
    #[test]
    fn grip_metrics_use_os_widths_and_sixteen_logical_pixel_inside_corners() {
        let rect = Rect {
            x: -200.0,
            y: 100.0,
            width: 300.0,
            height: 200.0,
        };
        for (dpi, fx, fy, pad) in [(96, 4, 5, 4), (144, 6, 8, 6)] {
            let metrics = GripMetrics::from_system(dpi, fx, fy, pad).unwrap();
            let point = |x, y| Point {
                x: rect.x + x,
                y: rect.y + y,
            };
            let left = Hit::Edge {
                left: true,
                right: false,
                top: false,
                bottom: false,
            };
            let top = Hit::Edge {
                left: false,
                right: false,
                top: true,
                bottom: false,
            };
            let corner = Hit::Edge {
                left: true,
                right: false,
                top: true,
                bottom: false,
            };
            assert_eq!(hit_test(rect, point(metrics.x, 80.0), metrics), left);
            assert_eq!(
                hit_test(rect, point(metrics.x + 0.01, 80.0), metrics),
                Hit::Inside
            );
            assert_eq!(hit_test(rect, point(80.0, metrics.y), metrics), top);
            assert_eq!(
                hit_test(rect, point(80.0, metrics.y + 0.01), metrics),
                Hit::Inside
            );
            assert_eq!(
                hit_test(rect, point(metrics.corner, metrics.y), metrics),
                corner
            );
            assert_eq!(
                hit_test(rect, point(metrics.corner + 0.01, metrics.y), metrics),
                top
            );
            assert_eq!(
                hit_test(rect, point(metrics.x, metrics.corner), metrics),
                corner
            );
            assert_eq!(
                hit_test(rect, point(metrics.x, metrics.corner + 0.01), metrics),
                left
            );
            assert_eq!(
                hit_test(rect, point(metrics.x + 0.01, metrics.y + 0.01), metrics),
                Hit::Inside
            );
            // Mirror every point into each of the other corners/edges.
            for (x, y) in [
                (rect.width - metrics.corner, metrics.y),
                (metrics.x, rect.height - metrics.corner),
                (rect.width - metrics.x, rect.height - metrics.corner),
            ] {
                assert!(matches!(
                    hit_test(rect, point(x, y), metrics),
                    Hit::Edge {
                        left: true,
                        top: true,
                        ..
                    } | Hit::Edge {
                        right: true,
                        top: true,
                        ..
                    } | Hit::Edge {
                        left: true,
                        bottom: true,
                        ..
                    } | Hit::Edge {
                        right: true,
                        bottom: true,
                        ..
                    }
                ));
            }
            assert_eq!(hit_test(rect, point(-0.01, 80.0), metrics), Hit::Outside);
        }
    }

    #[test]
    fn grip_metrics_cap_small_items_and_preserve_the_move_centre() {
        for dpi in [96, 144] {
            let metrics = GripMetrics::assumed(dpi);
            for (width, height) in [(1.0, 1.0), (8.0, 6.0), (20.0, 12.0)] {
                let rect = Rect {
                    x: 0.0,
                    y: 0.0,
                    width,
                    height,
                };
                let layout = metrics.layout(rect);
                let (x, y) = (layout.x.handles[0].length(), layout.y.handles[0].length());
                assert!(x <= width / 2.0 && y <= height / 2.0);
                assert_eq!(
                    hit_test(
                        rect,
                        Point {
                            x: width / 2.0,
                            y: height / 2.0
                        },
                        metrics
                    ),
                    Hit::Inside
                );
                assert!(matches!(
                    hit_test(rect, Point { x: 0.0, y: 0.0 }, metrics),
                    Hit::Edge {
                        left: true,
                        top: true,
                        ..
                    }
                ));
            }
        }
    }

    #[test]
    fn grip_metrics_missing_or_invalid_system_values_use_expected_windows_frame() {
        for dpi in [96, 144] {
            for (x, y, pad) in [(0, 4, 4), (4, 0, 4), (4, 4, -1), (i32::MAX, 4, 4)] {
                let metrics = GripMetrics::from_system(dpi, x, y, pad)
                    .unwrap_or_else(|| GripMetrics::assumed(dpi));
                assert_eq!(metrics.x, 8.0 * f64::from(dpi) / 96.0);
                assert_eq!(metrics.y, metrics.x);
                assert_eq!(metrics.corner, 16.0 * f64::from(dpi) / 96.0);
            }
            assert!(
                GripMetrics::from_system(dpi, 4, 4, 0).is_some(),
                "zero padding is valid"
            );
        }
        assert!(GripMetrics::from_system(0, 4, 4, 4).is_none());
    }
    #[test]
    fn ctrl_edge_crop_uses_unclamped_delta_while_editor_positions_stay_clamped() {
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
                    crop: NormRect {
                        left: 0.2,
                        top: 0.2,
                        right: 0.8,
                        bottom: 0.8,
                    },
                    ..Default::default()
                };
                let window = window_geometry(
                    size(),
                    &view,
                    Point {
                        x: 1300.0,
                        y: -300.0,
                    },
                    0.5,
                )
                .unwrap();
                let full = reset_crop(size(), &view, window).unwrap();
                let hit = Hit::Edge {
                    left: true,
                    top: true,
                    right: false,
                    bottom: false,
                };
                let delta = Point { x: -8.0, y: -4.0 };
                let local = Point {
                    x: window.rect.x,
                    y: window.rect.y,
                };
                let expected = edge_crop_from(
                    size(),
                    &view,
                    window,
                    local,
                    Point {
                        x: local.x + delta.x,
                        y: local.y + delta.y,
                    },
                    hit,
                )
                .unwrap();
                assert_ne!(expected.0, view.crop);
                for x in [full.rect.x - 100.0, full.rect.x + full.rect.width + 100.0] {
                    for y in [full.rect.y - 100.0, full.rect.y + full.rect.height + 100.0] {
                        let anchor = Point { x, y };
                        let next = Point {
                            x: x + delta.x,
                            y: y + delta.y,
                        };
                        // C editor continues to clamp positions outside the full
                        // preview; both samples select its same source corner.
                        assert_eq!(
                            source_point(full, &view, anchor),
                            source_point(full, &view, next)
                        );
                        let corner = source_point(full, &view, anchor);
                        assert!([0.0, 1.0].contains(&corner.x) && [0.0, 1.0].contains(&corner.y));
                        let (crop, actual) =
                            edge_crop_from(size(), &view, window, anchor, next, hit).unwrap();
                        for (a, b) in [
                            (crop.left, expected.0.left),
                            (crop.top, expected.0.top),
                            (crop.right, expected.0.right),
                            (crop.bottom, expected.0.bottom),
                            (actual.rect.x, expected.1.rect.x),
                            (actual.rect.y, expected.1.rect.y),
                            (actual.rect.width, expected.1.rect.width),
                            (actual.rect.height, expected.1.rect.height),
                        ] {
                            near(a, b);
                        }
                        near(
                            actual.rect.x + actual.rect.width,
                            window.rect.x + window.rect.width,
                        );
                        near(
                            actual.rect.y + actual.rect.height,
                            window.rect.y + window.rect.height,
                        );
                        assert_eq!(actual.scale, window.scale);
                    }
                }
            }
        }
    }

    #[test]
    fn ctrl_edge_crop_preserves_source_origin_for_all_edges_rotations_and_flips() {
        let size = ImageSize {
            width: 800,
            height: 400,
        };
        for rotation in [
            Rotation90::Deg0,
            Rotation90::Deg90,
            Rotation90::Deg180,
            Rotation90::Deg270,
        ] {
            for (flip_h, flip_v) in [(false, false), (true, false), (false, true), (true, true)] {
                for scale in [0.25, 1.0, 2.0] {
                    let view = ItemView {
                        rotation,
                        flip_h,
                        flip_v,
                        crop: NormRect {
                            left: 0.2,
                            top: 0.2,
                            right: 0.8,
                            bottom: 0.8,
                        },
                        ..Default::default()
                    };
                    let window = window_geometry(
                        size,
                        &view,
                        Point {
                            x: -900.0,
                            y: -80.0,
                        },
                        scale,
                    )
                    .unwrap();
                    for (x, y) in [
                        (-1, 0),
                        (1, 0),
                        (0, -1),
                        (0, 1),
                        (-1, -1),
                        (-1, 1),
                        (1, -1),
                        (1, 1),
                    ] {
                        let hit = Hit::Edge {
                            left: x < 0,
                            right: x > 0,
                            top: y < 0,
                            bottom: y > 0,
                        };
                        let anchor = Point {
                            x: window.rect.x + window.rect.width * (f64::from(x) + 1.0) / 2.0,
                            y: window.rect.y + window.rect.height * (f64::from(y) + 1.0) / 2.0,
                        };
                        let point = Point {
                            x: anchor.x - f64::from(x) * window.rect.width * 0.1,
                            y: anchor.y - f64::from(y) * window.rect.height * 0.1,
                        };
                        let (crop, next) =
                            edge_crop_from(size, &view, window, anchor, point, hit).unwrap();
                        assert_eq!(next.scale, window.scale);
                        let full = reset_crop(size, &view, window).unwrap();
                        let after = reset_crop(
                            size,
                            &ItemView {
                                crop,
                                ..view.clone()
                            },
                            next,
                        )
                        .unwrap();
                        assert!(
                            (full.rect.x - after.rect.x).abs() < 1e-9
                                && (full.rect.y - after.rect.y).abs() < 1e-9
                        );
                        if x >= 0 {
                            assert!((next.rect.x - window.rect.x).abs() < 1e-9);
                        }
                        if x <= 0 {
                            assert!(
                                (next.rect.x + next.rect.width - window.rect.x - window.rect.width)
                                    .abs()
                                    < 1e-9
                            );
                        }
                        if y >= 0 {
                            assert!((next.rect.y - window.rect.y).abs() < 1e-9);
                        }
                        if y <= 0 {
                            assert!(
                                (next.rect.y + next.rect.height
                                    - window.rect.y
                                    - window.rect.height)
                                    .abs()
                                    < 1e-9
                            );
                        }
                        let Hit::Edge {
                            left,
                            right,
                            top,
                            bottom,
                        } = source_hit(&view, hit)
                        else {
                            unreachable!()
                        };
                        for (selected, before, after) in [
                            (left, view.crop.left, crop.left),
                            (right, view.crop.right, crop.right),
                            (top, view.crop.top, crop.top),
                            (bottom, view.crop.bottom, crop.bottom),
                        ] {
                            assert_eq!(selected, (before - after).abs() > 1e-10);
                        }
                        // The full-image editor uses this same source-axis operation.
                        assert_eq!(
                            crop,
                            drag_crop(
                                view.crop,
                                source_point(full, &view, anchor),
                                source_point(full, &view, point),
                                source_hit(&view, hit),
                                Point {
                                    x: 1.0 / 800.0,
                                    y: 1.0 / 400.0
                                }
                            )
                        );
                        let outward = Point {
                            x: anchor.x + f64::from(x) * 10000.0,
                            y: anchor.y + f64::from(y) * 10000.0,
                        };
                        let (expanded, _) =
                            edge_crop_from(size, &view, window, anchor, outward, hit).unwrap();
                        assert!(expanded.is_valid());
                        for (selected, value, limit) in [
                            (left, expanded.left, 0.0),
                            (right, expanded.right, 1.0),
                            (top, expanded.top, 0.0),
                            (bottom, expanded.bottom, 1.0),
                        ] {
                            if selected {
                                assert!((value - limit).abs() < 1e-12);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn ctrl_edge_crop_minimum_handles_tiny_crops_low_scale_and_click_without_motion() {
        let size = ImageSize {
            width: 80,
            height: 40,
        };
        let hit = Hit::Edge {
            left: false,
            right: true,
            top: false,
            bottom: true,
        };
        for scale in [0.001, 0.25, 1.0] {
            for crop in [
                NormRect::default(),
                NormRect {
                    left: 0.25,
                    top: 0.25,
                    right: 0.25000001,
                    bottom: 0.25000001,
                },
            ] {
                let view = ItemView {
                    crop,
                    ..Default::default()
                };
                let window =
                    window_geometry(size, &view, Point { x: -200.0, y: 50.0 }, scale).unwrap();
                let anchor = Point {
                    x: window.rect.x + window.rect.width,
                    y: window.rect.y + window.rect.height,
                };
                assert_eq!(
                    edge_crop_from(size, &view, window, anchor, anchor, hit).unwrap(),
                    (crop, window)
                );
                let (small, geometry) = edge_crop_from(
                    size,
                    &view,
                    window,
                    anchor,
                    Point {
                        x: -10000.0,
                        y: -10000.0,
                    },
                    hit,
                )
                .unwrap();
                assert!(small.is_valid() && geometry.is_valid());
                let mx = (1.0 / 80.0_f64)
                    .max(1.0 / (80.0 * scale))
                    .min(1.0)
                    .min(crop.right - crop.left);
                let my = (1.0 / 40.0_f64)
                    .max(1.0 / (40.0 * scale))
                    .min(1.0)
                    .min(crop.bottom - crop.top);
                assert!(
                    small.right - small.left + 1e-12 >= mx
                        && small.bottom - small.top + 1e-12 >= my
                );
            }
        }
    }
    use super::*;

    #[test]
    fn hit_edges_use_inclusive_logical_pixels_and_resize_keeps_the_opposite_corner() {
        let before = window();
        assert_eq!(
            hit_test(
                before.rect,
                Point { x: 112.0, y: 250.0 },
                GripMetrics::assumed(144)
            ),
            Hit::Edge {
                left: true,
                right: false,
                top: false,
                bottom: false
            }
        );
        assert_eq!(
            hit_test(
                before.rect,
                Point {
                    x: 112.01,
                    y: 250.0
                },
                GripMetrics::assumed(144)
            ),
            Hit::Inside
        );
        assert_eq!(
            hit_test(
                before.rect,
                Point { x: 99.99, y: 250.0 },
                GripMetrics::assumed(144)
            ),
            Hit::Outside
        );
        let after = resize_from(
            before,
            Point { x: 100.0, y: 200.0 },
            Point { x: 0.0, y: 150.0 },
            Hit::Edge {
                left: true,
                right: false,
                top: true,
                bottom: false,
            },
        )
        .unwrap();
        near(
            after.rect.x + after.rect.width,
            before.rect.x + before.rect.width,
        );
        near(
            after.rect.y + after.rect.height,
            before.rect.y + before.rect.height,
        );
        near(after.rect.width / after.rect.height, 2.0);
        assert!(
            resize_from(
                before,
                Point { x: 0.0, y: 0.0 },
                Point {
                    x: f64::NAN,
                    y: 1.0
                },
                Hit::Inside
            )
            .is_none()
        );
    }

    #[test]
    fn crop_pointer_coordinates_invert_rotation_and_source_axis_flips() {
        let editor = window();
        for (rotation, expected) in [
            (Rotation90::Deg0, Point { x: 0.25, y: 0.75 }),
            (Rotation90::Deg90, Point { x: 0.75, y: 0.75 }),
            (Rotation90::Deg180, Point { x: 0.75, y: 0.25 }),
            (Rotation90::Deg270, Point { x: 0.25, y: 0.25 }),
        ] {
            let point = Point {
                x: editor.rect.x + editor.rect.width * 0.25,
                y: editor.rect.y + editor.rect.height * 0.75,
            };
            let view = ItemView {
                rotation,
                ..Default::default()
            };
            assert_eq!(source_point(editor, &view, point), expected);
            assert_eq!(
                source_point(
                    editor,
                    &ItemView {
                        flip_h: true,
                        flip_v: true,
                        ..view
                    },
                    point
                ),
                Point {
                    x: 1.0 - expected.x,
                    y: 1.0 - expected.y
                }
            );
        }
    }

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
    fn reset_crop_preserves_visible_screen_rect_for_all_rotations_and_flips() {
        for rotation in [
            Rotation90::Deg0,
            Rotation90::Deg90,
            Rotation90::Deg180,
            Rotation90::Deg270,
        ] {
            for flip_h in [false, true] {
                for flip_v in [false, true] {
                    for scale in [0.35, 1.0, 2.25] {
                        let view = ItemView {
                            crop: NormRect {
                                left: 0.125,
                                top: 0.2,
                                right: 0.7,
                                bottom: 0.85,
                            },
                            rotation,
                            flip_h,
                            flip_v,
                            opacity: 0.6,
                        };
                        let before =
                            window_geometry(size(), &view, Point { x: -80.0, y: 30.0 }, scale)
                                .unwrap();
                        let after = reset_crop(size(), &view, before).unwrap();
                        let bounds = transformed_bounds(size(), &view).unwrap();
                        near(after.rect.x + bounds.x * after.scale, before.rect.x);
                        near(after.rect.y + bounds.y * after.scale, before.rect.y);
                        near(bounds.width * after.scale, before.rect.width);
                        near(bounds.height * after.scale, before.rect.height);
                        assert_eq!(after.scale, before.scale);
                        let full = ItemView {
                            crop: NormRect::default(),
                            ..view
                        };
                        assert_eq!(
                            Some(after),
                            window_geometry(
                                size(),
                                &full,
                                Point {
                                    x: after.rect.x,
                                    y: after.rect.y
                                },
                                scale
                            )
                        );
                        // Deliberately keep the expanded image offscreen.
                        assert!(after.rect.x < before.rect.x && after.rect.y < before.rect.y);
                    }
                }
            }
        }
    }

    #[test]
    fn reset_crop_rejects_invalid_geometry_and_full_view_preserves_window() {
        assert_eq!(
            reset_crop(size(), &ItemView::default(), window()),
            Some(window())
        );
        assert!(
            reset_crop(
                size(),
                &ItemView::default(),
                WindowGeometry {
                    scale: 0.0,
                    ..window()
                }
            )
            .is_none()
        );
        assert!(
            reset_crop(
                ImageSize {
                    width: 0,
                    height: 1
                },
                &ItemView::default(),
                window()
            )
            .is_none()
        );
        assert!(
            reset_crop(
                size(),
                &ItemView {
                    crop: NormRect {
                        right: 0.0,
                        ..NormRect::default()
                    },
                    ..ItemView::default()
                },
                window()
            )
            .is_none()
        );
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
    fn incoming_staggered_window_is_clamped_after_size_and_scale_are_known() {
        let work = Rect {
            x: -1600.0,
            y: -200.0,
            width: 1200.0,
            height: 900.0,
        };
        for rotation in [Rotation90::Deg0, Rotation90::Deg90] {
            let view = ItemView {
                rotation,
                ..ItemView::default()
            };
            for point in [
                Point {
                    x: -1599.4,
                    y: -199.6,
                },
                Point {
                    x: -401.0,
                    y: 699.0,
                },
                Point {
                    x: 5000.0,
                    y: -5000.0,
                },
            ] {
                for scale in [0.375, 1.0, 20.0] {
                    let window = clamp_initial_placement(
                        ImageSize {
                            width: 201,
                            height: 99,
                        },
                        &view,
                        point,
                        scale,
                        work,
                    )
                    .unwrap();
                    assert!(window.rect.x >= work.x && window.rect.y >= work.y);
                    assert!(window.rect.x + window.rect.width.ceil() <= work.x + work.width);
                    assert!(window.rect.y + window.rect.height.ceil() <= work.y + work.height);
                    assert_eq!(
                        window,
                        window_geometry(
                            ImageSize {
                                width: 201,
                                height: 99
                            },
                            &view,
                            Point {
                                x: window.rect.x,
                                y: window.rect.y
                            },
                            window.scale
                        )
                        .unwrap()
                    );
                    assert!(window.scale <= scale);
                }
            }
        }
        let at_edge = clamp_initial_placement(
            ImageSize {
                width: 667,
                height: 100,
            },
            &ItemView::default(),
            Point {
                x: -400.0,
                y: 700.0,
            },
            0.5,
            work,
        )
        .unwrap();
        assert_eq!((at_edge.rect.x, at_edge.rect.y), (-734.0, 650.0));
        assert!(
            clamp_initial_placement(
                size(),
                &ItemView::default(),
                Point {
                    x: f64::NAN,
                    y: 0.0
                },
                1.0,
                work
            )
            .is_none()
        );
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
    fn offscreen_requires_48_dpi_scaled_pixels_on_both_axes_of_one_monitor() {
        let work = Rect {
            x: -1200.0,
            y: -900.0,
            width: 1200.0,
            height: 900.0,
        };
        for dpi in [96, 120, 144, 192] {
            let minimum = 48.0 * f64::from(dpi) / 96.0;
            let at_edge = Rect {
                x: -minimum,
                y: -minimum,
                width: 200.0,
                height: 200.0,
            };
            assert!(!is_offscreen(at_edge, &[(work, dpi)]));
            assert!(is_offscreen(
                Rect {
                    x: at_edge.x + 0.5,
                    ..at_edge
                },
                &[(work, dpi)]
            ));
            assert!(is_offscreen(
                Rect {
                    y: at_edge.y + 0.5,
                    ..at_edge
                },
                &[(work, dpi)]
            ));
            assert!(is_offscreen(Rect { x: -1.0, ..at_edge }, &[(work, dpi)]));
        }
        let tiny = Rect {
            x: -20.0,
            y: -12.0,
            width: 20.0,
            height: 12.0,
        };
        assert!(!is_offscreen(tiny, &[(work, 192)]));
        assert!(is_offscreen(Rect { x: -19.0, ..tiny }, &[(work, 192)]));
        assert!(is_offscreen(Rect { y: -11.0, ..tiny }, &[(work, 192)]));
        let wide_short = Rect {
            x: -48.0,
            y: -10.0,
            width: 200.0,
            height: 10.0,
        };
        assert!(!is_offscreen(wide_short, &[(work, 96)]));
        assert!(is_offscreen(wide_short, &[(work, 192)]));
        assert!(is_offscreen(window().rect, &[]));
        let edge = Rect {
            x: -60.0,
            y: -60.0,
            width: 200.0,
            height: 200.0,
        };
        assert!(is_offscreen(edge, &[(work, 192)]));
        assert!(!is_offscreen(edge, &[(work, 192), (work, 96)]));
        // Neither monitor alone has sufficient overlap in both directions.
        let current = Rect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 200.0,
        };
        let horizontal = Rect {
            x: 0.0,
            y: 180.0,
            width: 1200.0,
            height: 900.0,
        };
        let vertical = Rect {
            x: 180.0,
            y: 0.0,
            width: 1200.0,
            height: 900.0,
        };
        assert!(is_offscreen(current, &[(horizontal, 96), (vertical, 96)]));
        assert!(!is_offscreen(
            current,
            &[
                (horizontal, 96),
                (
                    Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 1200.0,
                        height: 900.0
                    },
                    96
                )
            ]
        ));
    }

    #[test]
    fn gather_staggers_inside_cursor_work_area_preserves_scale_and_only_shrinks_oversized() {
        let work = Rect {
            x: -1600.0,
            y: 100.0,
            width: 1200.0,
            height: 900.0,
        };
        let small = window();
        let large = WindowGeometry {
            rect: Rect {
                width: 2400.0,
                height: 1200.0,
                ..small.rect
            },
            scale: 3.0,
        };
        let inputs: Vec<_> = (0..35)
            .map(|index| ItemWindowGeometry {
                item: ItemId(index),
                window: if index == 2 { large } else { small },
            })
            .collect();
        let result = arrange_windows(&inputs, work, 144).unwrap();
        assert_eq!(result.len(), inputs.len());
        assert_eq!(
            (result[0].window.rect.x, result[0].window.rect.y),
            (work.x, work.y)
        );
        assert_eq!(
            (result[1].window.rect.x, result[1].window.rect.y),
            (work.x + 36.0, work.y + 36.0)
        );
        for (before, after) in inputs.iter().zip(&result) {
            assert_eq!(before.item, after.item);
            let rect = after.window.rect;
            assert!(rect.x >= work.x && rect.y >= work.y);
            assert!(
                rect.x + rect.width <= work.x + work.width
                    && rect.y + rect.height <= work.y + work.height
            );
            assert_eq!(
                after.window.scale,
                if before.item == ItemId(2) {
                    1.5
                } else {
                    before.window.scale
                }
            );
            assert!(!is_offscreen(rect, &[(work, 144)]));
        }
        assert_eq!(inputs[0].window, small);
        assert_eq!(arrange_windows(&[], work, 96), Some(Vec::new()));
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

    #[test]
    fn crop_entry_near_left_edge_reduces_scale_before_moving_frame() {
        let view = ItemView {
            crop: NormRect {
                left: 0.25,
                right: 0.75,
                ..NormRect::default()
            },
            ..ItemView::default()
        };
        let work = Rect {
            x: 0.0,
            y: 0.0,
            width: 1200.0,
            height: 900.0,
        };
        let before = window_geometry(size(), &view, Point { x: 100.0, y: 200.0 }, 1.0).unwrap();
        let session = enter_crop(size(), &view, before, work).unwrap();
        assert_eq!(session.editor.scale, 0.5);
        assert_eq!(session.editor.rect.x, 0.0);
        assert_eq!(commit_crop(&session, view.crop), Some(before));
    }

    #[test]
    fn unchanged_crop_at_all_screen_edges_restores_rect_and_scale_with_rotation_and_flips() {
        let size = ImageSize {
            width: 800,
            height: 600,
        };
        let work = Rect {
            x: 0.0,
            y: 0.0,
            width: 1200.0,
            height: 1000.0,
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
                    crop: NormRect {
                        left: 0.25,
                        top: 0.25,
                        right: 0.75,
                        bottom: 0.75,
                    },
                    ..ItemView::default()
                };
                let bounds = transformed_bounds(size, &view).unwrap();
                let center = Point {
                    x: (work.width - bounds.width) / 2.0,
                    y: (work.height - bounds.height) / 2.0,
                };
                for origin in [
                    Point { x: 100.0, ..center },
                    Point {
                        x: work.width - bounds.width - 100.0,
                        ..center
                    },
                    Point { y: 100.0, ..center },
                    Point {
                        y: work.height - bounds.height - 100.0,
                        ..center
                    },
                ] {
                    let before = window_geometry(size, &view, origin, 1.0).unwrap();
                    let session = enter_crop(size, &view, before, work).unwrap();
                    assert!(session.editor.scale < before.scale);
                    let editor = session.editor.rect;
                    assert!(editor.x >= work.x - 1e-8 && editor.y >= work.y - 1e-8);
                    assert!(editor.x + editor.width <= work.x + work.width + 1e-8);
                    assert!(editor.y + editor.height <= work.y + work.height + 1e-8);
                    near(editor.x + bounds.x * session.editor.scale, before.rect.x);
                    near(editor.y + bounds.y * session.editor.scale, before.rect.y);
                    let committed = commit_crop(&session, view.crop).unwrap();
                    near(committed.rect.x, before.rect.x);
                    near(committed.rect.y, before.rect.y);
                    near(committed.rect.width, before.rect.width);
                    near(committed.rect.height, before.rect.height);
                    assert_eq!(committed.scale, before.scale);
                }
            }
        }
    }

    #[test]
    fn crop_entry_moves_only_when_no_positive_anchored_scale_can_fit() {
        let view = ItemView {
            crop: NormRect {
                left: 0.25,
                right: 0.75,
                ..NormRect::default()
            },
            ..ItemView::default()
        };
        let work = Rect {
            x: 0.0,
            y: 0.0,
            width: 1200.0,
            height: 900.0,
        };
        // Any positive scale would put the full image left of this anchor.
        let before = window_geometry(size(), &view, Point { x: 0.0, y: 100.0 }, 1.0).unwrap();
        let session = enter_crop(size(), &view, before, work).unwrap();
        assert_eq!(session.editor.scale, 1.0);
        assert_eq!(session.editor.rect.x, work.x);
        assert!(commit_crop(&session, view.crop).unwrap().rect.x > before.rect.x);
    }

    #[test]
    fn tiny_crops_keep_positive_dimensions_through_flips_and_rotation() {
        let size = ImageSize {
            width: 1,
            height: 1,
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
                    crop: NormRect {
                        left: 0.0,
                        top: 0.0,
                        right: 1e-20,
                        bottom: 2e-20,
                    },
                    ..ItemView::default()
                };
                let bounds = transformed_bounds(size, &view).unwrap();
                let swapped = matches!(rotation, Rotation90::Deg90 | Rotation90::Deg270);
                assert_eq!(
                    (bounds.width, bounds.height),
                    if swapped {
                        (2e-20, 1e-20)
                    } else {
                        (1e-20, 2e-20)
                    }
                );
                let dpi = dpi_changed(
                    size,
                    &view,
                    Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 600.0,
                        height: 300.0,
                    },
                )
                .unwrap();
                assert!(dpi.is_valid());
            }
        }
    }

    #[test]
    fn geometry_rejects_overflowed_or_underflowed_scale_and_rect() {
        let tiny = f64::from_bits(1);
        let size = ImageSize {
            width: 1,
            height: 1,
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
                    crop: NormRect {
                        left: 0.0,
                        top: 0.0,
                        right: tiny,
                        bottom: tiny,
                    },
                    ..ItemView::default()
                };
                let bounds = transformed_bounds(size, &view).unwrap();
                assert_eq!((bounds.width, bounds.height), (tiny, tiny));
                assert!(
                    dpi_changed(
                        size,
                        &view,
                        Rect {
                            x: 0.0,
                            y: 0.0,
                            width: 600.0,
                            height: 300.0
                        }
                    )
                    .is_none()
                );
                assert!(window_geometry(size, &view, Point { x: 0.0, y: 0.0 }, tiny).is_none());
            }
        }
        assert!(
            dpi_changed(
                ImageSize {
                    width: u32::MAX,
                    height: u32::MAX
                },
                &ItemView::default(),
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: tiny,
                    height: 1.0
                }
            )
            .is_none()
        );
        let saved = WindowGeometry {
            rect: Rect {
                x: 300.0,
                y: 300.0,
                width: 1e300,
                height: 1e300,
            },
            scale: 1.0,
        };
        let work = Rect {
            x: 0.0,
            y: 0.0,
            width: 1e-300,
            height: 1e-300,
        };
        assert!(
            arrange_windows(
                &[ItemWindowGeometry {
                    item: ItemId(1),
                    window: saved
                }],
                work,
                96
            )
            .is_none()
        );
    }
}

/// Same one-step offset as the second admitted drop image. Notice anchors and
/// placement share this intended origin; final fitting may move the window back.
pub(crate) fn capture_placement_origin(rect: Rect, dpi: u32) -> Point {
    super::drop_input::staggered_point(
        Point {
            x: rect.x,
            y: rect.y,
        },
        1,
        dpi,
    )
}

/// Keep the captured physical extent (allowing the store's 8192 rounding), then
/// fit at the offset origin using exactly the drop/paste work-area rule.
pub(crate) fn capture_placement(
    image: ImageSize,
    rect: Rect,
    work: Rect,
    dpi: u32,
) -> Option<WindowGeometry> {
    if image.width == 0
        || image.height == 0
        || !rect.x.is_finite()
        || !rect.y.is_finite()
        || !rect.width.is_finite()
        || !rect.height.is_finite()
        || rect.width < 1.0
        || rect.height < 1.0
    {
        return None;
    }
    let scale = rect.width.max(rect.height) / f64::from(image.width.max(image.height));
    clamp_initial_placement(
        image,
        &crate::ref_board::model::ItemView::default(),
        capture_placement_origin(rect, dpi),
        scale,
        work,
    )
}

#[cfg(test)]
mod capture_tests {
    use super::*;

    #[test]
    fn capture_offsets_one_step_at_physical_scale_on_normal_and_negative_monitors() {
        for (x, y, dpi, offset) in [
            (30.0, 40.0, 96, 20.0),
            (-500.0, -300.0, 96, 20.0),
            (-500.0, -300.0, 144, 30.0),
        ] {
            let rect = Rect {
                x,
                y,
                width: 100.0,
                height: 80.0,
            };
            let work = Rect {
                x: x - 100.0,
                y: y - 100.0,
                width: 600.0,
                height: 400.0,
            };
            let geometry = capture_placement(
                ImageSize {
                    width: 100,
                    height: 80,
                },
                rect,
                work,
                dpi,
            )
            .unwrap();
            assert_eq!(
                geometry.rect,
                Rect {
                    x: x + offset,
                    y: y + offset,
                    ..rect
                }
            );
            assert_eq!(geometry.scale, 1.0);
        }
    }

    #[test]
    fn capture_placement_clamps_edges_and_shrinks_only_if_larger_than_work_area() {
        let work = Rect {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 300.0,
        };
        let edge = capture_placement(
            ImageSize {
                width: 80,
                height: 40,
            },
            Rect {
                x: 310.0,
                y: 250.0,
                width: 80.0,
                height: 40.0,
            },
            work,
            96,
        )
        .unwrap();
        assert_eq!(
            edge.rect,
            Rect {
                x: 320.0,
                y: 260.0,
                width: 80.0,
                height: 40.0
            }
        );
        assert_eq!(edge.scale, 1.0);
        let large = capture_placement(
            ImageSize {
                width: 600,
                height: 360,
            },
            Rect {
                x: 0.0,
                y: 0.0,
                width: 600.0,
                height: 360.0,
            },
            work,
            96,
        )
        .unwrap();
        assert_eq!((large.rect.x, large.rect.y), (0.0, 20.0));
        assert!((large.rect.width - 400.0).abs() < 1e-9);
        assert!((large.rect.height - 240.0).abs() < 1e-9);
        assert!((large.scale - 2.0 / 3.0).abs() < 1e-12);
        let full = capture_placement(
            ImageSize {
                width: 400,
                height: 300,
            },
            work,
            work,
            144,
        )
        .unwrap();
        assert_eq!(
            full.rect, work,
            "a full-work-area capture may have no remaining offset"
        );
        assert_eq!(full.scale, 1.0);
    }

    #[test]
    fn capture_store_resize_preserves_uniform_scale_before_work_area_fitting() {
        let rect = Rect {
            x: -30.0,
            y: 10.0,
            width: 8193.0,
            height: 2.0,
        };
        let size = ImageSize {
            width: 8192,
            height: 2,
        };
        let geometry = capture_placement(
            size,
            rect,
            Rect {
                x: -100.0,
                y: 0.0,
                width: 10000.0,
                height: 1000.0,
            },
            144,
        )
        .unwrap();
        assert_eq!((geometry.rect.x, geometry.rect.y), (0.0, 40.0));
        assert_eq!(geometry.rect.width, rect.width);
        assert!((geometry.rect.height - rect.height).abs() < 1.0);
        assert!((geometry.scale - 8193.0 / 8192.0).abs() < 1e-12);
        let fitted = capture_placement(
            size,
            rect,
            Rect {
                x: -100.0,
                y: 0.0,
                width: 1200.0,
                height: 900.0,
            },
            144,
        )
        .unwrap();
        assert_eq!((fitted.rect.x, fitted.rect.y), (-100.0, 40.0));
        assert!((fitted.rect.width - 1200.0).abs() < 1e-9);
        assert!((fitted.scale - 1200.0 / 8192.0).abs() < 1e-12);
    }
}
