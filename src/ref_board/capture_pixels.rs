//! CPU-only capture data. Coordinates are physical desktop pixels; rectangles
//! are half open. Pixels are top-down, tightly packed, display-oriented BGRA8
//! with opaque alpha (desktop duplication's alpha is not meaningful).

pub(super) const MAX_DESKTOP_BYTES: usize = 256 * 1024 * 1024;
pub(super) const MAX_STAGING_BYTES: usize = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CapturePoint {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CaptureRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl CaptureRect {
    pub fn from_edges(left: i32, top: i32, right: i32, bottom: i32) -> Result<Self, String> {
        let width = u32::try_from(i64::from(right) - i64::from(left))
            .map_err(|_| "invalid capture width")?;
        let height = u32::try_from(i64::from(bottom) - i64::from(top))
            .map_err(|_| "invalid capture height")?;
        let rect = Self {
            x: left,
            y: top,
            width,
            height,
        };
        rect.validate()?;
        Ok(rect)
    }

    pub fn validate(self) -> Result<(), String> {
        checked_pixel_bytes(self.width, self.height)?;
        i32::try_from(i64::from(self.x) + i64::from(self.width))
            .map_err(|_| "capture right edge overflow")?;
        i32::try_from(i64::from(self.y) + i64::from(self.height))
            .map_err(|_| "capture bottom edge overflow")?;
        Ok(())
    }

    /// Include the right/bottom *edge* so a drag can select the final pixel.
    pub fn clamp_point(self, point: CapturePoint) -> CapturePoint {
        CapturePoint {
            x: i64::from(point.x).clamp(i64::from(self.x), self.right()) as i32,
            y: i64::from(point.y).clamp(i64::from(self.y), self.bottom()) as i32,
        }
    }

    pub fn selection(self, anchor: CapturePoint, point: CapturePoint) -> Option<Self> {
        let a = self.clamp_point(anchor);
        let b = self.clamp_point(point);
        Self::from_edges(a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y)).ok()
    }

    pub fn contains_rect(self, other: Self) -> bool {
        other.width > 0
            && other.height > 0
            && other.x >= self.x
            && other.y >= self.y
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }

    pub fn intersection(self, other: Self) -> Option<Self> {
        Self::from_edges(
            self.x.max(other.x),
            self.y.max(other.y),
            self.right().min(other.right()) as i32,
            self.bottom().min(other.bottom()) as i32,
        )
        .ok()
    }

    pub fn right(self) -> i64 {
        i64::from(self.x) + i64::from(self.width)
    }
    pub fn bottom(self) -> i64 {
        i64::from(self.y) + i64::from(self.height)
    }
}

#[derive(Debug)]
pub(super) struct Output {
    pub rect: CaptureRect,
    pub bgra: Vec<u8>,
}

#[derive(Debug)]
pub(super) struct Desktop {
    pub outputs: Vec<Output>,
}

impl Desktop {
    pub fn validate(&self) -> Result<usize, String> {
        let bytes = checked_desktop_bytes(self.outputs.iter().map(|output| output.rect))?;
        for output in &self.outputs {
            if output.bgra.len() != checked_pixel_bytes(output.rect.width, output.rect.height)? {
                return Err("capture pixel length mismatch".into());
            }
        }
        Ok(bytes)
    }
}

pub(super) fn checked_pixel_bytes(width: u32, height: u32) -> Result<usize, String> {
    if width == 0 || height == 0 || width > 32768 || height > 32768 {
        return Err("invalid capture dimensions".into());
    }
    (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .filter(|&n| n <= MAX_DESKTOP_BYTES)
        .ok_or_else(|| "capture exceeds 256 MiB".into())
}

/// Validate every output and the sum before starting native/CPU allocations.
pub(super) fn checked_desktop_bytes(
    rects: impl IntoIterator<Item = CaptureRect>,
) -> Result<usize, String> {
    let mut total = 0usize;
    let mut any = false;
    for rect in rects {
        any = true;
        rect.validate()?;
        total = total
            .checked_add(checked_pixel_bytes(rect.width, rect.height)?)
            .filter(|&n| n <= MAX_DESKTOP_BYTES)
            .ok_or("capture desktop exceeds 256 MiB")?;
    }
    if !any {
        return Err("no capture outputs".into());
    }
    Ok(total)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Rotation {
    Identity,
    Clockwise90,
    Clockwise180,
    Clockwise270,
}

impl Rotation {
    pub fn dimensions(self, width: u32, height: u32) -> (u32, u32) {
        match self {
            Self::Identity | Self::Clockwise180 => (width, height),
            Self::Clockwise90 | Self::Clockwise270 => (height, width),
        }
    }
}

pub(super) fn checked_mapped_bytes(
    width: u32,
    height: u32,
    row_pitch: usize,
) -> Result<usize, String> {
    checked_pixel_bytes(width, height)?;
    if row_pitch < width as usize * 4 {
        return Err("capture row pitch is too short".into());
    }
    row_pitch
        .checked_mul(height as usize)
        .filter(|&n| n <= MAX_STAGING_BYTES && n <= isize::MAX as usize)
        .ok_or_else(|| "capture staging exceeds 256 MiB".into())
}

/// DXGI supplies an unrotated texture even for portrait outputs. Apply its
/// clockwise display rotation while removing row padding, with one allocation.
pub(super) fn normalize_bgra(
    source: &[u8],
    width: u32,
    height: u32,
    row_pitch: usize,
    rotation: Rotation,
) -> Result<Vec<u8>, String> {
    let mapped = checked_mapped_bytes(width, height, row_pitch)?;
    if source.len() < mapped {
        return Err("capture staging is truncated".into());
    }
    let count = checked_pixel_bytes(width, height)?;
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(count)
        .map_err(|_| "capture allocation failed")?;
    pixels.resize(count, 0);
    let (out_width, _) = rotation.dimensions(width, height);
    for y in 0..height as usize {
        for x in 0..width as usize {
            let (dx, dy) = match rotation {
                Rotation::Identity => (x, y),
                Rotation::Clockwise90 => (height as usize - 1 - y, x),
                Rotation::Clockwise180 => (width as usize - 1 - x, height as usize - 1 - y),
                Rotation::Clockwise270 => (y, width as usize - 1 - x),
            };
            let src = y * row_pitch + x * 4;
            let dst = (dy * out_width as usize + dx) * 4;
            pixels[dst..dst + 4].copy_from_slice(&source[src..src + 4]);
            pixels[dst + 3] = 255;
        }
    }
    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotations_remove_row_padding_and_preserve_channels() {
        let mut source = Vec::new();
        for row in [[1u8, 2, 3], [4u8, 5, 6]] {
            for value in row {
                source.extend_from_slice(&[value, value + 10, value + 20, 0]);
            }
            source.extend_from_slice(&[99; 4]);
        }
        for (rotation, expected) in [
            (Rotation::Identity, vec![1, 2, 3, 4, 5, 6]),
            (Rotation::Clockwise90, vec![4, 1, 5, 2, 6, 3]),
            (Rotation::Clockwise180, vec![6, 5, 4, 3, 2, 1]),
            (Rotation::Clockwise270, vec![3, 6, 2, 5, 1, 4]),
        ] {
            let normalized = normalize_bgra(&source, 3, 2, 16, rotation).unwrap();
            assert_eq!(
                normalized.chunks_exact(4).map(|p| p[0]).collect::<Vec<_>>(),
                expected
            );
            for pixel in normalized.chunks_exact(4) {
                assert_eq!(pixel, [pixel[0], pixel[0] + 10, pixel[0] + 20, 255]);
            }
        }
    }

    #[test]
    fn desktop_and_staging_caps_are_checked_before_copy() {
        let rect = CaptureRect {
            x: 0,
            y: 0,
            width: 8192,
            height: 8192,
        };
        assert_eq!(checked_desktop_bytes([rect]).unwrap(), MAX_DESKTOP_BYTES);
        assert!(checked_desktop_bytes([rect, rect]).is_err());
        assert!(checked_desktop_bytes([]).is_err());
        assert!(checked_pixel_bytes(u32::MAX, u32::MAX).is_err());
        assert!(checked_pixel_bytes(32769, 1).is_err());
        assert!(checked_mapped_bytes(2, 2, 7).is_err());
        assert!(checked_mapped_bytes(2, 2, usize::MAX).is_err());
        assert!(normalize_bgra(&[0; 15], 2, 2, 8, Rotation::Identity).is_err());
        assert!(checked_mapped_bytes(8192, 8192, 32769).is_err());
    }

    #[test]
    fn negative_monitor_coordinates_and_half_open_selection() {
        let monitor = CaptureRect::from_edges(-1920, -200, 0, 880).unwrap();
        let selected = monitor
            .selection(
                CapturePoint { x: -20, y: 100 },
                CapturePoint { x: -3000, y: 1000 },
            )
            .unwrap();
        assert_eq!(
            selected,
            CaptureRect::from_edges(-1920, 100, -20, 880).unwrap()
        );
        assert!(monitor.contains_rect(selected));
        assert!(
            monitor
                .selection(CapturePoint { x: 0, y: 0 }, CapturePoint { x: 50, y: 10 })
                .is_none()
        );
        assert!(
            CaptureRect {
                x: i32::MAX,
                y: 0,
                width: 1,
                height: 1
            }
            .validate()
            .is_err()
        );
    }
}
