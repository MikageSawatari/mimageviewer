//! Presentation constants and overlay order; no input ownership or time policy.
use super::geometry::{Point, Rect};
pub(crate) const HINT_TEXT: &str = "Ctrl+ドラッグ: 切り抜き";
pub(crate) const HINT_STYLE: u32 = 0x0008_0000 | 0x20 | 0x0800_0000 | 0x80;
pub(crate) const HINT_ALPHA: u8 = 255;
pub(crate) const REASSERT_FLAGS: u32 = 0x1 | 0x2 | 0x10; // NOSIZE | NOMOVE | NOACTIVATE
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Overlay {
    Hint,
    Notice,
}
pub(crate) fn overlay_order(hint: bool, notice: bool) -> Vec<Overlay> {
    [(hint, Overlay::Hint), (notice, Overlay::Notice)]
        .into_iter()
        .filter_map(|(visible, overlay)| visible.then_some(overlay))
        .collect()
}
pub(crate) fn hint_rect(point: Point, work: Rect, width: i32, height: i32, dpi: u32) -> Rect {
    let offset = 16.0 * f64::from(dpi.max(1)) / 96.0;
    let width = f64::from(width.max(1)).min(work.width);
    let height = f64::from(height.max(1)).min(work.height);
    Rect {
        x: (point.x + offset).clamp(work.x, work.x + work.width - width),
        y: (point.y + offset).clamp(work.y, work.y + work.height - height),
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hint_styles_and_overlay_order_are_nonactivating_layered_and_notice_last() {
        assert_eq!(HINT_STYLE, 0x0008_0000 | 0x20 | 0x0800_0000 | 0x80);
        assert_eq!(HINT_ALPHA, 255);
        assert_eq!(REASSERT_FLAGS, 0x1 | 0x2 | 0x10);
        assert_eq!(overlay_order(true, true), [Overlay::Hint, Overlay::Notice]);
        assert_eq!(overlay_order(false, true), [Overlay::Notice]);
        assert_eq!(overlay_order(true, false), [Overlay::Hint]);
        assert!(overlay_order(false, false).is_empty());
        let work = Rect {
            x: -1000.0,
            y: -400.0,
            width: 700.0,
            height: 500.0,
        };
        for dpi in [96, 144, 192] {
            let rect = hint_rect(Point { x: -301.0, y: 99.0 }, work, 250, 35, dpi);
            assert!(
                rect.x >= work.x
                    && rect.y >= work.y
                    && rect.x + rect.width <= work.x + work.width
                    && rect.y + rect.height <= work.y + work.height
            );
        }
    }
}
