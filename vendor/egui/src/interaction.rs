//! How mouse and touch interzcts with widgets.

use crate::{Id, InputState, Key, Pos2, WidgetRects, hit_test, id, input_state, memory};

use self::{hit_test::WidgetHits, id::IdSet, input_state::PointerEvent, memory::InteractionState};

/// Calculated at the start of each frame
/// based on:
/// * Widget rects from precious frame
/// * Mouse/touch input
/// * Current `InteractionState`.
#[derive(Clone, Default)]
pub struct InteractionSnapshot {
    /// The widget that got clicked this frame.
    pub clicked: Option<Id>,

    /// This widget was long-pressed on a touch screen,
    /// so trigger a secondary click on it (context menu).
    pub long_touched: Option<Id>,

    /// Drag started on this widget this frame.
    ///
    /// This will also be found in `dragged` this frame.
    pub drag_started: Option<Id>,

    /// This widget is being dragged this frame.
    ///
    /// Set the same frame a drag starts,
    /// but unset the frame a drag ends.
    ///
    /// NOTE: this may not have a corresponding [`crate::WidgetRect`],
    /// if this for instance is a drag-and-drop widget which
    /// isn't painted whilst being dragged
    pub dragged: Option<Id>,

    /// This widget was let go this frame,
    /// after having been dragged.
    ///
    /// The widget will not be found in [`Self::dragged`] this frame.
    pub drag_stopped: Option<Id>,

    /// The actual pointer terminal that stopped `drag_stopped`, in global points.
    /// Unknown-position and non-pointer cancellation have no operation point.
    pub drag_stopped_pos: Option<Pos2>,

    /// A small set of widgets (usually 0-1) that the pointer is hovering over.
    ///
    /// Show these widgets as highlighted, if they are interactive.
    ///
    /// While dragging or clicking something, nothing else is hovered.
    ///
    /// Use [`Self::contains_pointer`] to find a drop-zone for drag-and-drop.
    pub hovered: IdSet,

    /// All widgets that contain the pointer this frame,
    /// regardless if the user is currently clicking or dragging.
    ///
    /// This is usually a larger set than [`Self::hovered`],
    /// and can be used for e.g. drag-and-drop zones.
    pub contains_pointer: IdSet,
}

impl InteractionSnapshot {
    pub fn ui(&self, ui: &mut crate::Ui) {
        let Self {
            clicked,
            long_touched,
            drag_started,
            dragged,
            drag_stopped,
            drag_stopped_pos: _,
            hovered,
            contains_pointer,
        } = self;

        fn id_ui<'a>(ui: &mut crate::Ui, widgets: impl IntoIterator<Item = &'a Id>) {
            for id in widgets {
                ui.label(id.short_debug_format());
            }
        }

        crate::Grid::new("interaction").show(ui, |ui| {
            ui.label("clicked");
            id_ui(ui, clicked);
            ui.end_row();

            ui.label("long_touched");
            id_ui(ui, long_touched);
            ui.end_row();

            ui.label("drag_started");
            id_ui(ui, drag_started);
            ui.end_row();

            ui.label("dragged");
            id_ui(ui, dragged);
            ui.end_row();

            ui.label("drag_stopped");
            id_ui(ui, drag_stopped);
            ui.end_row();

            ui.label("hovered");
            id_ui(ui, hovered);
            ui.end_row();

            ui.label("contains_pointer");
            id_ui(ui, contains_pointer);
            ui.end_row();
        });
    }
}

pub(crate) fn interact(
    prev_snapshot: &InteractionSnapshot,
    widgets: &WidgetRects,
    hits: &WidgetHits,
    press_hits: &[WidgetHits],
    input: &InputState,
    interaction: &mut InteractionState,
) -> InteractionSnapshot {
    profiling::function_scope!();

    if let Some(id) = interaction.potential_click_id
        && !widgets.contains(id)
    {
        // The widget we were interested in clicking is gone.
        interaction.potential_click_id = None;
    }
    if let Some(id) = interaction.potential_drag_id
        && !widgets.contains(id)
    {
        // The widget we were interested in dragging is gone.
        // This is fine! This could be drag-and-drop,
        // and the widget being dragged is now "in the air" and thus
        // not registered in the new frame.
    }

    let mut clicked = None;
    let mut dragged = prev_snapshot.dragged;
    let mut released_drag = None;
    let mut long_touched = None;

    if input.key_pressed(Key::Escape) {
        // Abort dragging on escape
        dragged = None;
        interaction.potential_drag_id = None;
    }

    if input.is_long_touch() {
        // We implement "press-and-hold for context menu" on touch screens here
        if let Some(widget) = interaction
            .potential_click_id
            .and_then(|id| widgets.get(id))
        {
            dragged = None;
            clicked = Some(widget.id);
            long_touched = Some(widget.id);
            interaction.potential_click_id = None;
            interaction.potential_drag_id = None;
        }
    }

    // Note: in the current code a press-release in the same frame is NOT considered a drag.
    let press_count = input
        .pointer
        .pointer_events
        .iter()
        .filter(|event| matches!(event, PointerEvent::Pressed { .. }))
        .count();
    debug_assert_eq!(
        press_hits.len(),
        press_count,
        "press hit-tests must match the ordered pointer presses"
    );
    // An inconsistent column supplies no new candidates in release builds.
    let press_hits = if press_hits.len() == press_count {
        press_hits
    } else {
        &[]
    };
    let mut press_index = 0;
    for pointer_event in &input.pointer.pointer_events {
        match pointer_event {
            PointerEvent::Moved(_) => {}

            PointerEvent::Pressed { .. } => {
                // §1.1074: last-position hits remain for hover/drag continuation.
                // A missing entry must never assign a different-position target.
                let hits = press_hits.get(press_index);
                press_index += 1;
                // Maybe new click?
                if interaction.potential_click_id.is_none() {
                    interaction.potential_click_id = hits.and_then(|hits| hits.click).map(|w| w.id);
                }

                // Maybe new drag?
                if interaction.potential_drag_id.is_none() {
                    interaction.potential_drag_id = hits.and_then(|hits| hits.drag).map(|w| w.id);
                }
            }

            PointerEvent::Released {
                click, position, ..
            } => {
                if click.is_some()
                    && !input.pointer.is_decidedly_dragging()
                    && let Some(widget) = interaction
                        .potential_click_id
                        .and_then(|id| widgets.get(id))
                {
                    clicked = Some(widget.id);
                }

                interaction.potential_drag_id = None;
                interaction.potential_click_id = None;
                if let Some(owner) = dragged {
                    // Only the terminal that actually retires this live owner
                    // supplies its stop point. A later click cannot supply one
                    // after Escape, an unknown Up, or another cancellation.
                    released_drag = Some((owner, *position));
                }
                dragged = None;
            }
        }
    }

    if dragged.is_none() {
        // Check if we started dragging something new:
        if let Some(widget) = interaction.potential_drag_id.and_then(|id| widgets.get(id))
            && widget.enabled
        {
            let is_dragged = if widget.sense.senses_click() && widget.sense.senses_drag() {
                // This widget is sensitive to both clicks and drags.
                // When the mouse first is pressed, it could be either,
                // so we postpone the decision until we know.
                //
                // …unless the pointer has left the widget: a click has to be
                // released on the widget, so once the pointer is outside there is
                // nothing left to wait for.
                //
                // Deciding here means a thin drag handle (narrower than
                // `max_click_dist`) doesn't spend the decision window as neither
                // hovered nor dragged, which would make its highlight blink out.
                // The hit-test picks up widgets within `interact_radius`, so
                // `hits.click` can name such a handle even when the pointer is a
                // few points outside it.
                //
                // A widget on top might "steal" the click hit, but then the pointer is still inside
                // us, and pressing that button must not start a drag. So we check both.
                let pointer_is_inside = hits.contains_pointer.iter().any(|w| w.id == widget.id);
                let could_still_be_clicked =
                    pointer_is_inside || hits.click.is_some_and(|hit| hit.id == widget.id);
                input.pointer.is_decidedly_dragging() || !could_still_be_clicked
            } else {
                // This widget is just sensitive to drags, so we can mark it as dragged right away:
                widget.sense.senses_drag()
            };

            if is_dragged {
                dragged = Some(widget.id);
            }
        }
    }

    if !input.pointer.could_any_button_be_click() {
        interaction.potential_click_id = None;
    }

    if !input.pointer.any_down() || input.pointer.latest_pos().is_none() {
        interaction.potential_click_id = None;
        interaction.potential_drag_id = None;
    }

    // ------------------------------------------------------------------------

    let drag_changed = dragged != prev_snapshot.dragged;
    let drag_stopped = drag_changed.then_some(prev_snapshot.dragged).flatten();
    let drag_stopped_pos = released_drag
        .filter(|(owner, _)| Some(*owner) == drag_stopped)
        .and_then(|(_, pos)| pos);
    // A terminal followed by a fresh press is a new operation, even on the
    // same widget. Its final Response owns the new hold, not the old stop.
    let drag_started = (drag_changed || released_drag.is_some())
        .then_some(dragged)
        .flatten();

    // if let Some(drag_started) = drag_started {
    //     eprintln!(
    //         "Started dragging {} {:?}",
    //         drag_started.id.short_debug_format(),
    //         drag_started.rect
    //     );
    // }

    let contains_pointer: IdSet =
        itertools::chain!(&hits.contains_pointer, &hits.click, &hits.drag)
            .map(|w| w.id)
            .collect();

    let hovered = if clicked.is_some() || dragged.is_some() || long_touched.is_some() {
        // If currently clicking or dragging, only that and nothing else is hovered.
        itertools::chain!(&clicked, &dragged, &long_touched)
            .copied()
            .collect()
    } else {
        // We may be hovering an interactive widget or two.
        // We must also consider the case where non-interactive widgets
        // are _on top_ of an interactive widget.
        // For instance: a label in a draggable window.
        // In that case we want to hover _both_ widgets,
        // otherwise we won't see tooltips for the label.
        //
        // So: we want to hover _all_ widgets above the interactive widget (if any),
        // but none below it (an interactive widget stops the hover search).
        //
        // To know when to stop we need to first know the order of the widgets,
        // which luckily we already have in `hits.close`.

        let order = |id| hits.close.iter().position(|w| w.id == id);

        let click_order = hits.click.and_then(|w| order(w.id)).unwrap_or(0);
        let drag_order = hits.drag.and_then(|w| order(w.id)).unwrap_or(0);
        let top_interactive_order = click_order.max(drag_order);

        let mut hovered: IdSet = core::iter::chain(&hits.click, &hits.drag)
            .map(|w| w.id)
            .collect();

        for w in &hits.contains_pointer {
            let is_interactive = w.sense.senses_click() || w.sense.senses_drag();
            if is_interactive {
                // The only interactive widgets we mark as hovered are the ones
                // in `hits.click` and `hits.drag`!
            } else {
                let is_on_top_of_the_interactive_widget =
                    top_interactive_order <= order(w.id).unwrap_or(0);
                if is_on_top_of_the_interactive_widget {
                    hovered.insert(w.id);
                }
            }
        }

        hovered
    };

    InteractionSnapshot {
        clicked,
        long_touched,
        drag_started,
        dragged,
        drag_stopped,
        drag_stopped_pos,
        hovered,
        contains_pointer,
    }
}

#[cfg(test)]
mod press_hit_count_tests {
    use super::*;
    use crate::{
        Event, LayerId, Modifiers, PointerButton, RawInput, Rect, Sense, WidgetRect, pos2,
    };

    fn last_position_widget(sense: Sense) -> WidgetRect {
        let rect = Rect::from_min_max(pos2(10.0, 10.0), pos2(90.0, 50.0));
        WidgetRect {
            id: Id::unique("last-position-only"),
            parent_id: Id::NULL,
            layer_id: LayerId::background(),
            rect,
            interact_rect: rect,
            sense,
            enabled: true,
            visible: true,
        }
    }

    fn last_position_hits(sense: Sense) -> WidgetHits {
        let widget = last_position_widget(sense);
        WidgetHits {
            click: sense.senses_click().then_some(widget),
            drag: sense.senses_drag().then_some(widget),
            ..Default::default()
        }
    }

    fn interact_with_press_hits(
        press_hits: &[WidgetHits],
        edges: &[bool],
        sense: Sense,
    ) -> (InteractionSnapshot, InteractionState) {
        let widget = last_position_widget(sense);
        let mut widgets = WidgetRects::default();
        widgets.insert(widget.layer_id, widget, Default::default());
        let input = InputState::default().begin_pass(
            RawInput {
                events: edges
                    .iter()
                    .map(|&pressed| Event::PointerButton {
                        pos: widget.rect.center(),
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    })
                    .collect(),
                ..Default::default()
            },
            false,
            1.0,
            Default::default(),
        );
        let mut interaction = InteractionState::default();
        let snapshot = interact(
            &InteractionSnapshot::default(),
            &widgets,
            &last_position_hits(sense),
            press_hits,
            &input,
            &mut interaction,
        );
        (snapshot, interaction)
    }

    fn click_with_press_hits(press_hits: &[WidgetHits]) -> InteractionSnapshot {
        interact_with_press_hits(press_hits, &[true, false], Sense::click_and_drag()).0
    }

    fn assert_no_held_candidates(press_hits: &[WidgetHits], sense: Sense) {
        // No release: it must not erase a wrongly assigned drag candidate.
        // Drag-only sense starts immediately if a last-position fallback leaks in.
        let (snapshot, interaction) = interact_with_press_hits(press_hits, &[true], sense);
        assert_eq!(interaction.potential_click_id, None);
        assert_eq!(interaction.potential_drag_id, None);
        assert_eq!(snapshot.drag_started, None);
        assert_eq!(snapshot.dragged, None);
    }

    #[test]
    fn matching_press_hit_starts_drag_without_release() {
        let sense = Sense::drag();
        let (snapshot, interaction) =
            interact_with_press_hits(&[last_position_hits(sense)], &[true], sense);
        let owner = Some(last_position_widget(sense).id);
        assert_eq!(interaction.potential_click_id, None);
        assert_eq!(interaction.potential_drag_id, owner);
        assert_eq!(snapshot.drag_started, owner);
        assert_eq!(snapshot.dragged, owner);
    }

    #[test]
    fn empty_press_hit_does_not_use_last_position_hit() {
        assert!(
            click_with_press_hits(&[WidgetHits::default()])
                .clicked
                .is_none()
        );
        for sense in [Sense::click_and_drag(), Sense::drag()] {
            assert_no_held_candidates(&[WidgetHits::default()], sense);
        }
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "press hit-tests must match the ordered pointer presses")]
    fn missing_press_hit_is_a_debug_assertion() {
        click_with_press_hits(&[]);
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "press hit-tests must match the ordered pointer presses")]
    fn extra_press_hit_is_a_debug_assertion() {
        click_with_press_hits(&[WidgetHits::default(), WidgetHits::default()]);
    }

    #[test]
    #[cfg(not(debug_assertions))]
    fn missing_press_hit_does_not_use_last_position_hit_in_release() {
        let snapshot = click_with_press_hits(&[]);
        assert!(snapshot.clicked.is_none());
        for sense in [Sense::click_and_drag(), Sense::drag()] {
            assert_no_held_candidates(&[], sense);
        }
    }

    #[test]
    #[cfg(not(debug_assertions))]
    fn extra_press_hit_does_not_use_any_candidate_in_release() {
        let sense = Sense::click_and_drag();
        let extra_hits = [last_position_hits(sense), last_position_hits(sense)];
        assert!(click_with_press_hits(&extra_hits).clicked.is_none());
        for sense in [sense, Sense::drag()] {
            // A valid first entry makes accepting an overlong prefix observable.
            let extra_hits = [last_position_hits(sense), last_position_hits(sense)];
            assert_no_held_candidates(&extra_hits, sense);
        }
    }
}
