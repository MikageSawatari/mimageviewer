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
    let inner = (width - 14.0).max(0.0);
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
        (used + 14.0).min(width),
        (content_size.y + 14.0).min((hud_top - container.top() - 14.0).max(0.0)),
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

fn cancel_owned_controls(ctx: &egui::Context, ids: Vec<egui::Id>) {
    let Some(registration) = ctx.viewport_registration(ctx.viewport_id()) else {
        return;
    };
    for id in ids {
        if ctx.dragged_id() == Some(id)
            || ctx
                .read_response(id)
                .is_some_and(|r| r.is_pointer_button_down_on())
        {
            // Ownership is checked in this viewport before using the integration
            // cancellation API; unlike stop_dragging, cancellation has no release.
            ctx.cancel_pointer_button_for(registration, egui::PointerButton::Primary, id);
        }
    }
}

/// End at the owning viewport's next HUD entry when its input is not current.
/// Keep the registration lifetime so a retired viewport's IDs cannot be reused.
pub(crate) fn finish_controls_in_viewport(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    ids: Vec<egui::Id>,
) {
    if ctx.viewport_id() == viewport {
        cancel_owned_controls(ctx, ids);
    } else if let Some(registration) = ctx.viewport_registration(viewport) {
        let key = egui::Id::unique("playback_pending_control_finish").with(viewport);
        ctx.data_mut(|data| {
            let mut pending = data
                .get_temp::<(egui::ViewportRegistration, Vec<egui::Id>)>(key)
                .filter(|(old, _)| *old == registration)
                .map(|(_, ids)| ids)
                .unwrap_or_default();
            for id in ids {
                if !pending.contains(&id) {
                    pending.push(id);
                }
            }
            data.insert_temp(key, (registration, pending));
        });
    }
}

pub(crate) fn finish_pending_controls(ctx: &egui::Context) {
    let viewport = ctx.viewport_id();
    let key = egui::Id::unique("playback_pending_control_finish").with(viewport);
    type Pending = (egui::ViewportRegistration, Vec<egui::Id>);
    let pending = ctx.data_mut(|data| {
        let pending = data.get_temp::<Pending>(key);
        data.remove::<Pending>(key);
        pending
    });
    if let Some((registration, ids)) = pending
        && ctx.viewport_registration(viewport) == Some(registration)
    {
        cancel_owned_controls(ctx, ids);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_overflow_groups_split_only_when_too_wide_and_scroll() {
        let groups = [
            vec![(0, 80.0)],
            vec![(1, 28.0), (2, 28.0), (3, 28.0), (4, 28.0)],
        ];
        for width in [16.0, 120.0, 200.0, 640.0] {
            let container = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 200.0));
            let panel = overflow_panel_layout(&groups, container, container, 64.0);
            assert!(panel.frame.is_finite());
            assert!(panel.frame.width() >= 0.0 && panel.frame.height() <= 50.0);
            assert_eq!(
                panel.frame.height(),
                (panel.content_size.y + 14.0).min(50.0)
            );
            if width <= 120.0 {
                assert!(panel.content_size.y > panel.frame.height());
            }
            assert_eq!(panel.items.len(), 5);
            for (i, (_, rect)) in panel.items.iter().enumerate() {
                assert!(rect.left() >= 0.0 && rect.top() >= 0.0);
                assert!(rect.right() <= panel.content_size.x);
                assert!(rect.bottom() <= panel.content_size.y);
                for (_, other) in &panel.items[..i] {
                    let overlap = rect.intersect(*other);
                    assert!(overlap.width() <= 0.0 || overlap.height() <= 0.0);
                }
            }
            let grouped = &panel.items[1..];
            if width - 30.0 >= 4.0 * 28.0 + 3.0 * 8.0 {
                assert!(grouped.iter().all(|(_, r)| r.top() == grouped[0].1.top()));
            } else {
                assert!(grouped.iter().any(|(_, r)| r.top() != grouped[0].1.top()));
            }
        }
    }

    #[test]
    fn playback_overflow_popup_transition_table_and_helper_writeback() {
        use PlaybackPopup::*;
        for initial in [Closed, BarSpeed, Overflow, OverflowSpeed] {
            let mut popup = initial;
            popup.toggle_more();
            assert_eq!(
                popup,
                if initial.overflow_open() {
                    Closed
                } else {
                    Overflow
                }
            );
            popup.toggle_more();
            assert_eq!(
                popup,
                if initial.overflow_open() {
                    Overflow
                } else {
                    Closed
                }
            );
            popup = initial;
            popup.write_speed(false, false, false);
            assert_eq!(
                popup, initial,
                "unchanged helper cannot undo another transition"
            );
            popup.write_speed(true, true, true);
            assert_eq!(popup, initial);
        }
        for (initial, has_more, expected) in [
            (BarSpeed, true, Closed),
            (OverflowSpeed, true, Overflow),
            (OverflowSpeed, false, Closed),
            (Overflow, false, Closed),
            (Overflow, true, Overflow),
            (Closed, true, Closed),
        ] {
            let mut popup = initial;
            popup.speed_moved(has_more);
            assert_eq!(popup, expected);
        }
        let mut popup = Overflow;
        popup.write_speed(false, true, true);
        assert_eq!(popup, OverflowSpeed);
        popup.write_speed(true, false, true);
        assert_eq!(popup, Overflow);
        popup = Closed;
        popup.write_speed(false, true, false);
        assert_eq!(popup, BarSpeed);
        popup.write_speed(true, false, false);
        assert_eq!(popup, Closed);
    }
    #[test]
    fn playback_overflow_finish_moved_control_owns_pressed_or_dragged_id_only() {
        for move_before in [false, true] {
            let ctx = egui::Context::default();
            let old = egui::Id::unique("moving_control");
            let other = egui::Id::unique("other_control");
            let rect = Rect::from_min_size(pos2(20.0, 20.0), vec2(144.0, 28.0));
            let run = |events| {
                let output = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        ui.interact(rect, old, egui::Sense::click_and_drag());
                    },
                );
                crate::egui_output::discard_headless_output(output);
            };
            run(vec![]);
            run(vec![egui::Event::PointerMoved(rect.center())]);
            run(vec![egui::Event::PointerButton {
                pos: rect.center(),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }]);
            if move_before {
                run(vec![egui::Event::PointerMoved(
                    rect.center() + vec2(24.0, 0.0),
                )]);
            }
            assert!(ctx.read_response(old).unwrap().is_pointer_button_down_on());
            let dragged = ctx.dragged_id();
            finish_moved_control(&ctx, other);
            assert_eq!(ctx.dragged_id(), dragged);
            assert!(ctx.read_response(old).unwrap().is_pointer_button_down_on());
            finish_moved_control(&ctx, old);
            run(vec![egui::Event::PointerMoved(
                rect.center() + vec2(48.0, 0.0),
            )]);
            assert!(!ctx.read_response(old).unwrap().dragged());
            assert!(!ctx.read_response(old).unwrap().is_pointer_button_down_on());
        }
    }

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
