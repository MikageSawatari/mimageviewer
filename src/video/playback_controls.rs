//! Geometry and state shared by the two playback HUDs.
use egui::{Rect, Vec2, pos2, vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaybackChildKind {
    Speed,
    Norm,
    Part,
}

impl PlaybackChildKind {
    pub(crate) const ALL: [Self; 3] = [Self::Speed, Self::Norm, Self::Part];

    pub(crate) fn survives_modal(self) -> bool {
        matches!(self, Self::Norm | Self::Part)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaybackControlPlace {
    Bar,
    Panel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PlaybackPopup {
    #[default]
    Closed,
    Overflow,
    Child {
        kind: PlaybackChildKind,
        place: PlaybackControlPlace,
    },
}

impl PlaybackPopup {
    pub(crate) fn child(kind: PlaybackChildKind, place: PlaybackControlPlace) -> Self {
        Self::Child { kind, place }
    }

    pub(crate) fn is_open(self) -> bool {
        self != Self::Closed
    }

    pub(crate) fn overflow_open(self) -> bool {
        matches!(
            self,
            Self::Overflow
                | Self::Child {
                    place: PlaybackControlPlace::Panel,
                    ..
                }
        )
    }

    pub(crate) fn child_kind(self) -> Option<PlaybackChildKind> {
        match self {
            Self::Child { kind, .. } => Some(kind),
            Self::Closed | Self::Overflow => None,
        }
    }

    pub(crate) fn child_open(self, kind: PlaybackChildKind) -> bool {
        self.child_kind() == Some(kind)
    }

    pub(crate) fn visible(self, modal: bool) -> Self {
        if modal { Self::Closed } else { self }
    }

    pub(crate) fn retain_during_modal(&mut self) {
        if !self
            .child_kind()
            .is_some_and(PlaybackChildKind::survives_modal)
        {
            *self = Self::Closed;
        }
    }

    pub(crate) fn toggle_more(&mut self) {
        *self = if self.overflow_open() {
            Self::Closed
        } else {
            Self::Overflow
        };
    }

    /// Only apply an actual helper transition; other menus may have opened meanwhile.
    pub(crate) fn write_child(
        &mut self,
        kind: PlaybackChildKind,
        before: bool,
        after: bool,
        place: PlaybackControlPlace,
    ) {
        if before != after {
            *self = match (place, after) {
                (_, true) => Self::Child { kind, place },
                (PlaybackControlPlace::Panel, false) => Self::Overflow,
                (PlaybackControlPlace::Bar, false) => Self::Closed,
            };
        }
    }

    pub(crate) fn child_moved(&mut self, kind: PlaybackChildKind, has_more: bool) {
        *self = match *self {
            Self::Child {
                kind: open,
                place: PlaybackControlPlace::Bar,
            } if open == kind => Self::Closed,
            Self::Child {
                kind: open,
                place: PlaybackControlPlace::Panel,
            } if open == kind && has_more => Self::Overflow,
            Self::Overflow
            | Self::Child {
                place: PlaybackControlPlace::Panel,
                ..
            } if !has_more => Self::Closed,
            other => other,
        };
    }

    /// Reconcile the owning place against the current layout. A newly drawn
    /// button can belong to a child retained through a modal.
    pub(crate) fn reconcile_child_place(
        &mut self,
        kind: PlaybackChildKind,
        place: Option<PlaybackControlPlace>,
        has_more: bool,
    ) {
        if matches!(*self, Self::Child { kind: open, place: old }
            if open == kind && Some(old) != place)
            || !has_more && self.overflow_open()
        {
            self.child_moved(kind, has_more);
        }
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

/// HUD pointer ownership is separate from synthetic script input. Keep its
/// termination queue in a small plugin so cancellation precedes all new input.
#[derive(Default)]
struct PlaybackInputPlugin {
    pending: Vec<(egui::ViewportRegistration, egui::Id)>,
}

impl egui::Plugin for PlaybackInputPlugin {
    fn debug_name(&self) -> &'static str {
        "miv_playback_input"
    }
    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        self.pending.retain(|&(registration, id)| {
            if ctx.viewport_registration(registration.viewport_id()) != Some(registration) {
                return false;
            }
            if registration.viewport_id() != input.viewport_id {
                return true;
            }
            ctx.cancel_pointer_button_for(registration, egui::PointerButton::Primary, id);
            false
        });
    }
}

pub(crate) fn record_pressed_control(
    ctx: &egui::Context,
    ids: impl IntoIterator<Item = egui::Id>,
) -> Option<(egui::ViewportRegistration, egui::Id)> {
    let _ = ctx.plugin_or_default::<PlaybackInputPlugin>();
    if !ctx.input(|i| i.pointer.primary_down()) {
        return None;
    }
    let id = ids.into_iter().find(|id| {
        ctx.dragged_id() == Some(*id)
            || ctx
                .read_response(*id)
                .is_some_and(|r| r.is_pointer_button_down_on())
    })?;
    Some((ctx.viewport_registration(ctx.viewport_id())?, id))
}

pub(crate) fn queue_control_finish(
    ctx: &egui::Context,
    owner: (egui::ViewportRegistration, egui::Id),
) {
    let handle = ctx.plugin_or_default::<PlaybackInputPlugin>();
    let mut plugin = handle.lock();
    if !plugin.pending.contains(&owner) {
        plugin.pending.push(owner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_input_termination_discards_retired_registration() {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let child = egui::ViewportId::from_hash_of("retired_playback");
        let mut raw = egui::RawInput {
            viewport_id: child,
            ..Default::default()
        };
        raw.viewports.entry(child).or_default().parent = Some(egui::ViewportId::ROOT);
        ctx.run_ui(raw, |ui| {
            record_pressed_control(ui.ctx(), []);
        })
        .drop_without_applying_deltas();
        let registration = ctx.viewport_registration(child).unwrap();
        queue_control_finish(&ctx, (registration, egui::Id::unique("old_drag")));
        ctx.run_ui(Default::default(), |ui| {
            ui.ctx().approve_viewport_retirement(registration);
        })
        .drop_without_applying_deltas();
        assert!(ctx.viewport_registration(child).is_none());
        ctx.run_ui(Default::default(), |_| {})
            .drop_without_applying_deltas();
        assert!(
            ctx.plugin::<PlaybackInputPlugin>()
                .lock()
                .pending
                .is_empty()
        );
        ctx.run_ui(Default::default(), |ui| {
            ui.ctx()
                .show_viewport_deferred(child, Default::default(), |_, _| {});
        })
        .drop_without_applying_deltas();
        let new_registration = ctx.viewport_registration(child).unwrap();
        assert_ne!(new_registration, registration);
        let id = egui::Id::unique("old_drag");
        let rect = Rect::from_min_size(pos2(20.0, 20.0), vec2(100.0, 30.0));
        let run_child = |events| {
            let mut raw = egui::RawInput {
                viewport_id: child,
                events,
                ..Default::default()
            };
            raw.viewports.entry(child).or_default().parent = Some(egui::ViewportId::ROOT);
            ctx.run_ui(raw, |ui| {
                ui.interact(rect, id, egui::Sense::click_and_drag());
            })
            .drop_without_applying_deltas();
        };
        run_child(vec![]);
        run_child(vec![egui::Event::PointerMoved(rect.center())]);
        run_child(vec![egui::Event::PointerButton {
            pos: rect.center(),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }]);
        run_child(vec![egui::Event::PointerMoved(
            rect.center() + vec2(20.0, 0.0),
        )]);
        assert_eq!(
            ctx.viewport_for(child, |v| v.interact_widgets.dragged),
            Some(id)
        );
        queue_control_finish(&ctx, (registration, id));
        run_child(vec![egui::Event::PointerMoved(
            rect.center() + vec2(30.0, 0.0),
        )]);
        assert_eq!(ctx.viewport_registration(child), Some(new_registration));
        assert!(ctx.viewport_for(child, |v| v.input.pointer.primary_down()));
        assert_eq!(
            ctx.viewport_for(child, |v| v.interact_widgets.dragged),
            Some(id),
            "old lifetime must not cancel a new drag of the same ID"
        );
        assert!(
            ctx.plugin::<PlaybackInputPlugin>()
                .lock()
                .pending
                .is_empty()
        );
    }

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
        use PlaybackChildKind::Speed;
        use PlaybackControlPlace::{Bar, Panel};
        use PlaybackPopup::*;
        let bar_speed = PlaybackPopup::child(Speed, Bar);
        let overflow_speed = PlaybackPopup::child(Speed, Panel);
        for initial in [Closed, bar_speed, Overflow, overflow_speed] {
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
            popup.write_child(Speed, false, false, Bar);
            assert_eq!(
                popup, initial,
                "unchanged helper cannot undo another transition"
            );
            popup.write_child(Speed, true, true, Panel);
            assert_eq!(popup, initial);
        }
        for (initial, has_more, expected) in [
            (bar_speed, true, Closed),
            (overflow_speed, true, Overflow),
            (overflow_speed, false, Closed),
            (Overflow, false, Closed),
            (Overflow, true, Overflow),
            (Closed, true, Closed),
        ] {
            let mut popup = initial;
            popup.child_moved(Speed, has_more);
            assert_eq!(popup, expected);
        }
        let mut popup = Overflow;
        popup.write_child(Speed, false, true, Panel);
        assert_eq!(popup, overflow_speed);
        popup.write_child(Speed, true, false, Panel);
        assert_eq!(popup, Overflow);
        popup = Closed;
        popup.write_child(Speed, false, true, Bar);
        assert_eq!(popup, bar_speed);
        popup.write_child(Speed, true, false, Bar);
        assert_eq!(popup, Closed);
    }

    #[test]
    fn stem_1406_part_retained_during_modal_and_closed_on_move() {
        for place in [PlaybackControlPlace::Bar, PlaybackControlPlace::Panel] {
            let expected = PlaybackPopup::child(PlaybackChildKind::Part, place);
            let mut popup = expected;
            popup.retain_during_modal();
            assert_eq!(popup, expected);
            assert_eq!(popup.visible(true), PlaybackPopup::Closed);
            assert_eq!(popup.visible(false), expected);
            popup.reconcile_child_place(PlaybackChildKind::Part, None, true);
            assert_eq!(
                popup,
                if place == PlaybackControlPlace::Panel {
                    PlaybackPopup::Overflow
                } else {
                    PlaybackPopup::Closed
                }
            );
        }
    }

    #[test]
    fn norm_popup_1377_child_transitions_and_modal_projection() {
        use PlaybackChildKind::{Norm, Speed};
        use PlaybackControlPlace::{Bar, Panel};
        use PlaybackPopup::{Closed, Overflow};
        for place in [Bar, Panel] {
            for initial_kind in PlaybackChildKind::ALL {
                let mut popup = PlaybackPopup::child(initial_kind, place);
                let other = if initial_kind == Speed { Norm } else { Speed };
                popup.write_child(other, false, true, place);
                assert_eq!(popup, PlaybackPopup::child(other, place));
                popup.child_moved(initial_kind, true);
                assert_eq!(popup, PlaybackPopup::child(other, place));
                assert_eq!(popup.visible(true), Closed);
                popup.retain_during_modal();
                let expected = if other == Norm {
                    PlaybackPopup::child(Norm, place)
                } else {
                    Closed
                };
                assert_eq!(popup, expected);
                assert_eq!(popup.visible(false), expected);
                popup.reconcile_child_place(other, Some(place), true);
                assert_eq!(popup, expected);
                popup.child_moved(other, true);
                assert_eq!(
                    popup,
                    if other == Norm && place == Panel {
                        Overflow
                    } else {
                        Closed
                    }
                );
            }
            let mut popup = PlaybackPopup::child(Norm, place);
            popup.write_child(Norm, true, false, place);
            assert_eq!(popup, if place == Bar { Closed } else { Overflow });
        }
        let mut overflow = Overflow;
        overflow.retain_during_modal();
        assert_eq!(overflow, Closed);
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
        let mut state = PlaybackPopup::child(PlaybackChildKind::Speed, PlaybackControlPlace::Panel);
        state.write_child(
            PlaybackChildKind::Speed,
            true,
            false,
            PlaybackControlPlace::Panel,
        );
        assert_eq!(state, PlaybackPopup::Overflow);
        state.toggle_more();
        assert_eq!(state, PlaybackPopup::Closed);
        state = PlaybackPopup::Overflow;
        state.write_child(
            PlaybackChildKind::Speed,
            false,
            false,
            PlaybackControlPlace::Bar,
        );
        assert_eq!(state, PlaybackPopup::Overflow);
    }
}
