//! Geometry and state shared by the two playback HUDs.
use egui::{Rect, Vec2, pos2, vec2};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PlaybackPopup {
    #[default]
    Closed,
    BarSpeed,
    Overflow,
    OverflowSpeed,
}

impl PlaybackPopup {
    pub(crate) fn is_open(self) -> bool {
        self != Self::Closed
    }
    pub(crate) fn overflow_open(self) -> bool {
        matches!(self, Self::Overflow | Self::OverflowSpeed)
    }
    pub(crate) fn speed_open(self) -> bool {
        matches!(self, Self::BarSpeed | Self::OverflowSpeed)
    }
    pub(crate) fn toggle_more(&mut self) {
        *self = if self.overflow_open() {
            Self::Closed
        } else {
            Self::Overflow
        };
    }
    /// Only apply an actual helper transition; other menus may have opened meanwhile.
    pub(crate) fn write_speed(&mut self, before: bool, after: bool, panel: bool) {
        if before != after {
            *self = match (panel, after) {
                (true, true) => Self::OverflowSpeed,
                (true, false) => Self::Overflow,
                (false, true) => Self::BarSpeed,
                (false, false) => Self::Closed,
            };
        }
    }
    pub(crate) fn speed_moved(&mut self, has_more: bool) {
        *self = match *self {
            Self::BarSpeed => Self::Closed,
            Self::OverflowSpeed if has_more => Self::Overflow,
            Self::Overflow | Self::OverflowSpeed if !has_more => Self::Closed,
            other => other,
        };
    }
}

#[derive(Clone, Debug)]
pub(crate) struct OverflowPanelLayout {
    pub(crate) frame: Rect,
    /// Content-local rectangles; the ScrollArea supplies offset and clipping.
    pub(crate) items: Vec<(usize, Rect)>,
    pub(crate) content_size: Vec2,
}

/// Groups stay together unless wider than the entire content width.
/// Each tuple contains an item index and its nominal bar width.
pub(crate) fn overflow_panel_layout(
    groups: &[Vec<(usize, f32)>],
    more: Rect,
    container: Rect,
    hud_top: f32,
) -> OverflowPanelLayout {
    let width = (container.width() - 16.0).max(0.0);
    let inner = (width - 12.0).max(0.0);
    let mut items = Vec::new();
    let (mut x, mut y) = (0.0, 0.0);
    let mut used = 0.0_f32;
    for group in groups {
        let group_width =
            group.iter().map(|(_, w)| *w).sum::<f32>() + 8.0 * group.len().saturating_sub(1) as f32;
        if group_width <= inner && x > 0.0 && x + group_width > inner {
            x = 0.0;
            y += 36.0;
        }
        for &(item, nominal) in group {
            let w = nominal.min(inner).max(0.0);
            if x > 0.0 && x + w > inner {
                x = 0.0;
                y += 36.0;
            }
            items.push((item, Rect::from_min_size(pos2(x, y), vec2(w, 28.0))));
            used = used.max(x + w);
            x += w + 8.0;
        }
    }
    let content_size = vec2(used, if items.is_empty() { 0.0 } else { y + 28.0 });
    let size = vec2(
        (used + 12.0).min(width),
        (content_size.y + 12.0).min((hud_top - container.top() - 8.0).max(0.0)),
    );
    let left = (more.right() - size.x).clamp(
        container.left() + 8.0,
        (container.right() - size.x - 8.0).max(container.left() + 8.0),
    );
    let top = (hud_top - size.y - 6.0).max(container.top() + 8.0);
    OverflowPanelLayout {
        frame: Rect::from_min_size(pos2(left, top), size),
        items,
        content_size,
    }
}

pub(crate) fn finish_moved_control(ctx: &egui::Context, old_id: egui::Id) {
    if ctx.dragged_id() == Some(old_id)
        || ctx
            .read_response(old_id)
            .is_some_and(|r| r.is_pointer_button_down_on())
    {
        ctx.stop_dragging();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overflow_geometry_wraps_and_stays_inside() {
        for width in [120.0, 240.0, 640.0] {
            let container = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 480.0));
            let panel = overflow_panel_layout(
                &[vec![(0, 144.0)], vec![(1, 28.0), (2, 28.0)]],
                Rect::from_min_size(pos2(width - 38.0, 440.0), vec2(28.0, 28.0)),
                container,
                430.0,
            );
            assert!(container.contains_rect(panel.frame));
            for (i, (_, rect)) in panel.items.iter().enumerate() {
                assert!(rect.right() <= panel.content_size.x);
                for (_, other) in &panel.items[..i] {
                    assert!(!rect.intersects(*other));
                }
            }
        }
    }
    #[test]
    fn child_speed_selection_returns_to_overflow() {
        let mut state = PlaybackPopup::OverflowSpeed;
        state.write_speed(true, false, true);
        assert_eq!(state, PlaybackPopup::Overflow);
        state.toggle_more();
        assert_eq!(state, PlaybackPopup::Closed);
        state = PlaybackPopup::Overflow;
        state.write_speed(false, false, false);
        assert_eq!(state, PlaybackPopup::Overflow);
    }
}
