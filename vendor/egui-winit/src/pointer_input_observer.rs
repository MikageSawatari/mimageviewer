//! Observation at the boundary where a native event becomes egui pointer input.
//!
//! This does not replace input delivery or interpret native touch history. A
//! shared observer can associate a gesture with its owner before a later egui
//! pass drains the already queued input.

use std::sync::Arc;

use egui::{Context, Event, PointerButton, TouchPhase, ViewportId};
use winit::event::{ElementState, MouseButton, WindowEvent};

/// Physical origin, even when egui also promotes touch to a primary pointer or
/// simulates touch from a mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerInputSource {
    Mouse,
    Touch(u64),
}

/// A phase proved at the native pointer conversion boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NormalizedPointerInput {
    Pressed(PointerInputSource),
    Released(PointerInputSource),
    /// A native cancellation, ownership transfer, or an unmatched mouse release
    /// (no forwarded hold). A forwarded hold can end without a pointer position.
    Cancelled(PointerInputSource),
}

/// Called synchronously at the conversion boundary, outside the Context data lock.
/// A change of pointer owner can cancel the old operation before observing the new press.
/// Observers should enqueue into their shared input owner only; they must not reenter
/// the application or eframe.
///
/// Return an opaque provenance token when accepting a Pressed input. It is
/// inserted immediately before that input's first raw start event, so queued
/// input retains its owner association across take/append and deferred passes.
/// Other phases ignore the return value. Returning None leaves input unchanged.
pub type PointerInputObserver =
    Arc<dyn Fn(&Context, ViewportId, NormalizedPointerInput) -> Option<egui::Id> + Send + Sync>;

/// A physical primary press which could not reach the normalized observer.
/// Diagnostics only: no input is synthesized or retried for these failures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerInputDiscardReason {
    ObserverNotInstalled,
    PointerPositionUnavailable,
}

pub(crate) fn log_pressed_discard(
    ctx: &Context,
    viewport: ViewportId,
    reason: PointerInputDiscardReason,
    input_source: PointerInputSource,
) {
    let source = match input_source {
        PointerInputSource::Mouse => "ClientClick",
        PointerInputSource::Touch(_) => "TouchTap",
    };
    log::info!(target: "egui_winit::pointer_input_observer::diagnostic",
        "[detached-activation] boundary=normalized_input source={source} decision={reason:?} input=Pressed({input_source:?}) viewport={viewport:?} registration={:?}",
        ctx.viewport_registration(viewport),
    );
}

fn observer_id() -> egui::Id {
    egui::Id::unique("egui_winit::pointer_input_observer")
}

/// Install or remove the observer shared by all window States of this Context.
/// Existing queued input is never replayed to a newly installed observer.
pub fn set_observer(ctx: &Context, observer: Option<PointerInputObserver>) {
    ctx.data_mut(|data| {
        if let Some(observer) = observer {
            data.insert_temp(observer_id(), observer);
        } else {
            data.remove::<PointerInputObserver>(observer_id());
        }
    });
}

fn observer(ctx: &Context) -> Option<PointerInputObserver> {
    ctx.data(|data| data.get_temp::<PointerInputObserver>(observer_id()))
}

/// End a forwarded mouse operation before a real touch takes ownership.
pub(crate) fn cancel_mouse(ctx: &Context, viewport: ViewportId) {
    if let Some(observer) = observer(ctx) {
        let _ = observer(
            ctx,
            viewport,
            NormalizedPointerInput::Cancelled(PointerInputSource::Mouse),
        );
    }
}

pub(crate) fn observe(
    ctx: &Context,
    viewport: ViewportId,
    event: &WindowEvent,
    events: &mut Vec<Event>,
    events_before: usize,
) {
    let Some(input) = normalized_input(event, &events[events_before..]) else {
        return;
    };
    if let Some(observer) = observer(ctx) {
        let provenance = observer(ctx, viewport, input);
        if let NormalizedPointerInput::Pressed(_) = input
            && let Some(provenance) = provenance
            && let Some(start) = events[events_before..].iter().position(|event| {
                matches!(
                    event,
                    Event::Touch {
                        phase: TouchPhase::Start,
                        ..
                    } | Event::PointerButton {
                        button: PointerButton::Primary,
                        pressed: true,
                        ..
                    }
                )
            })
        {
            events.insert(
                events_before + start,
                Event::PointerInputProvenance(provenance),
            );
        }
    } else if let NormalizedPointerInput::Pressed(source) = input {
        log_pressed_discard(
            ctx,
            viewport,
            PointerInputDiscardReason::ObserverNotInstalled,
            source,
        );
    }
}

fn normalized_input(event: &WindowEvent, appended: &[Event]) -> Option<NormalizedPointerInput> {
    match event {
        WindowEvent::MouseInput {
            state,
            button: MouseButton::Left,
            ..
        } => {
            let pressed = *state == ElementState::Pressed;
            let emitted = appended.iter().any(|event| {
                matches!(event, Event::PointerButton {
                    button: PointerButton::Primary,
                    pressed: emitted_pressed,
                    ..
                } if *emitted_pressed == pressed)
                    || (!pressed
                        && matches!(
                            event,
                            Event::PointerButtonReleased {
                                button: PointerButton::Primary,
                                ..
                            }
                        ))
            });
            match (pressed, emitted) {
                (true, true) => Some(NormalizedPointerInput::Pressed(PointerInputSource::Mouse)),
                (true, false) => None,
                (false, true) => Some(NormalizedPointerInput::Released(PointerInputSource::Mouse)),
                (false, false) => {
                    Some(NormalizedPointerInput::Cancelled(PointerInputSource::Mouse))
                }
            }
        }
        WindowEvent::Touch(touch) => {
            let phase = crate::to_egui_touch_phase(touch.phase);
            // Use the raw touch, not the optional primary-pointer promotion.
            // A second finger still has an independent physical gesture.
            let emitted = appended.iter().any(|event| {
                matches!(event, Event::Touch { id, phase: emitted_phase, .. }
                    if id.0 == touch.id && *emitted_phase == phase)
            });
            if !emitted {
                return None;
            }
            let source = PointerInputSource::Touch(touch.id);
            match phase {
                TouchPhase::Start => Some(NormalizedPointerInput::Pressed(source)),
                TouchPhase::End => Some(NormalizedPointerInput::Released(source)),
                TouchPhase::Cancel => Some(NormalizedPointerInput::Cancelled(source)),
                TouchPhase::Move => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HasDisplayHandle, State};
    use std::sync::Mutex;
    use winit::{dpi::PhysicalPosition, event::DeviceId};

    struct NoDisplay;

    impl HasDisplayHandle for NoDisplay {
        fn display_handle(
            &self,
        ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
            Err(raw_window_handle::HandleError::Unavailable)
        }
    }

    type Observed = Arc<Mutex<Vec<(ViewportId, NormalizedPointerInput)>>>;

    fn fixture() -> (State, Observed) {
        let ctx = Context::default();
        let observed: Observed = Default::default();
        let sink = observed.clone();
        set_observer(
            &ctx,
            Some(Arc::new(move |_, viewport, input| {
                sink.lock().unwrap().push((viewport, input));
                None
            })),
        );
        (
            State::new(ctx, ViewportId::ROOT, &NoDisplay, None, None, None),
            observed,
        )
    }

    fn mouse(pressed: bool, button: MouseButton) -> WindowEvent {
        WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state: if pressed {
                ElementState::Pressed
            } else {
                ElementState::Released
            },
            button,
        }
    }

    fn touch(id: u64, phase: winit::event::TouchPhase) -> WindowEvent {
        WindowEvent::Touch(winit::event::Touch {
            device_id: DeviceId::dummy(),
            phase,
            location: PhysicalPosition::new(20.0, 40.0),
            force: None,
            id,
        })
    }

    // Window/EventLoop creation is deliberately excluded. Exercise the same
    // real State producers and observer boundary, supplying the window's scale
    // directly. on_window_event supplies this scale from the actual Window.
    fn dispatch(state: &mut State, event: &WindowEvent) -> Vec<Event> {
        let before = state.egui_input.events.len();
        state.on_pointer_event(event, 2.0);
        state.egui_input.events[before..].to_vec()
    }

    fn moved(x: f64, y: f64) -> WindowEvent {
        WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: PhysicalPosition::new(x, y),
        }
    }

    fn left() -> WindowEvent {
        WindowEvent::CursorLeft {
            device_id: DeviceId::dummy(),
        }
    }

    fn entered() -> WindowEvent {
        WindowEvent::CursorEntered {
            device_id: DeviceId::dummy(),
        }
    }

    fn primary_position(events: &[Event]) -> Option<egui::Pos2> {
        events.iter().find_map(|event| match event {
            Event::PointerButton {
                pos,
                pressed: true,
                button: PointerButton::Primary,
                ..
            } => Some(*pos),
            _ => None,
        })
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn realmachine55_cursor_reentry_at_same_position_restores_press_and_observer() {
        let (mut state, observed) = fixture();
        dispatch(&mut state, &moved(40.0, 60.0));
        assert_eq!(dispatch(&mut state, &left()), vec![Event::PointerGone]);
        assert_eq!(state.pointer_pos_in_points, None);
        assert_eq!(
            dispatch(&mut state, &entered()),
            vec![Event::PointerMoved(egui::pos2(20.0, 30.0))]
        );
        assert_eq!(
            primary_position(&dispatch(&mut state, &mouse(true, MouseButton::Left))),
            Some(egui::pos2(20.0, 30.0))
        );
        assert_eq!(
            phases(&observed),
            vec![NormalizedPointerInput::Pressed(PointerInputSource::Mouse)]
        );
    }

    #[test]
    fn realmachine55_cursor_reentry_new_moved_overwrites_restored_position() {
        let (mut state, _) = fixture();
        dispatch(&mut state, &moved(40.0, 60.0));
        dispatch(&mut state, &left());
        dispatch(&mut state, &entered());
        dispatch(&mut state, &moved(80.0, 100.0));
        assert_eq!(
            primary_position(&dispatch(&mut state, &mouse(true, MouseButton::Left))),
            Some(egui::pos2(40.0, 50.0))
        );
    }

    #[test]
    fn realmachine55_captured_outside_release_is_terminal_without_position() {
        let (mut state, observed) = fixture();
        dispatch(&mut state, &moved(40.0, 60.0));
        dispatch(&mut state, &mouse(true, MouseButton::Left));
        dispatch(&mut state, &moved(-40.0, 60.0));
        dispatch(&mut state, &left());
        dispatch(&mut state, &mouse(false, MouseButton::Left));
        assert_eq!(
            phases(&observed),
            vec![
                NormalizedPointerInput::Pressed(PointerInputSource::Mouse),
                NormalizedPointerInput::Released(PointerInputSource::Mouse),
            ]
        );
        let events = state.egui_input_mut().take().events;
        let ctx = state.egui_ctx.clone();
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |_| {},
        )
        .drop_without_applying_deltas();
        assert!(!ctx.input(|input| input.pointer.primary_down()));
        assert_eq!(ctx.input(|input| input.pointer.hover_pos()), None);
        assert!(!ctx.input(|input| input.pointer.any_click()));
    }

    #[test]
    fn realmachine55_positionless_mouse_terminal_is_owned_once_per_button() {
        for button in [
            MouseButton::Left,
            MouseButton::Right,
            MouseButton::Middle,
            MouseButton::Back,
            MouseButton::Forward,
        ] {
            let (mut state, _) = fixture();
            dispatch(&mut state, &moved(40.0, 60.0));
            dispatch(&mut state, &mouse(true, button));
            dispatch(&mut state, &left());
            let terminal = dispatch(&mut state, &mouse(false, button));
            assert!(
                matches!(terminal.as_slice(), [Event::PointerButtonReleased { button: released, .. }] if Some(*released) == crate::translate_mouse_button(button))
            );
            assert!(dispatch(&mut state, &mouse(false, button)).is_empty());
        }
    }

    #[test]
    fn realmachine55_touch_promotion_does_not_own_a_physical_mouse_terminal() {
        for phase in [
            winit::event::TouchPhase::Ended,
            winit::event::TouchPhase::Cancelled,
        ] {
            let (mut state, observed) = fixture();
            dispatch(&mut state, &touch(1, winit::event::TouchPhase::Started));
            dispatch(&mut state, &touch(1, phase));
            assert!(dispatch(&mut state, &mouse(false, MouseButton::Left)).is_empty());
            assert_eq!(
                phases(&observed).last(),
                Some(&NormalizedPointerInput::Cancelled(
                    PointerInputSource::Mouse
                ))
            );
        }
    }

    #[test]
    fn realmachine55_simulated_touch_and_physical_mouse_both_end_without_cursor() {
        let (mut state, _) = fixture();
        state.simulate_touch_screen = true;
        dispatch(&mut state, &moved(40.0, 60.0));
        dispatch(&mut state, &mouse(true, MouseButton::Left));
        dispatch(&mut state, &moved(-40.0, 80.0));
        dispatch(&mut state, &left());
        let terminal = dispatch(&mut state, &mouse(false, MouseButton::Left));
        assert!(
            matches!(terminal.as_slice(), [Event::PointerButtonReleased { .. }, Event::Touch { phase: TouchPhase::Cancel, pos, .. }] if *pos == egui::pos2(-20.0,40.0))
        );
        assert!(!state.any_pointer_button_down);
    }

    #[test]
    fn realmachine55_cursor_reentry_without_history_does_not_invent_position() {
        let (mut state, observed) = fixture();
        assert!(dispatch(&mut state, &entered()).is_empty());
        assert!(dispatch(&mut state, &mouse(true, MouseButton::Left)).is_empty());
        assert!(phases(&observed).is_empty());
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn realmachine55_cursor_reentry_uses_current_effective_pixels_per_point() {
        let (mut state, observed) = fixture();
        dispatch(&mut state, &moved(40.0, 60.0));
        dispatch(&mut state, &left());
        state.on_pointer_event(&entered(), 4.0);
        assert_eq!(
            primary_position(&dispatch(&mut state, &mouse(true, MouseButton::Left))),
            Some(egui::pos2(10.0, 15.0))
        );
        assert_eq!(phases(&observed).len(), 1);
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn realmachine55_cursor_history_survives_touch_end_and_cancel() {
        for phase in [
            winit::event::TouchPhase::Ended,
            winit::event::TouchPhase::Cancelled,
        ] {
            let (mut state, _) = fixture();
            dispatch(&mut state, &moved(40.0, 60.0));
            dispatch(&mut state, &touch(1, winit::event::TouchPhase::Started));
            dispatch(&mut state, &touch(1, phase));
            assert_eq!(state.pointer_pos_in_points, None);
            dispatch(&mut state, &entered());
            assert_eq!(
                primary_position(&dispatch(&mut state, &mouse(true, MouseButton::Left))),
                Some(egui::pos2(20.0, 30.0))
            );
        }
    }

    #[test]
    fn realmachine55_recreated_state_does_not_inherit_cursor_history() {
        let (mut old, _) = fixture();
        dispatch(&mut old, &moved(40.0, 60.0));
        let mut new = State::new(
            old.egui_ctx.clone(),
            old.viewport_id,
            &NoDisplay,
            None,
            None,
            None,
        );
        assert!(dispatch(&mut new, &entered()).is_empty());
        assert!(dispatch(&mut new, &mouse(true, MouseButton::Left)).is_empty());
    }

    #[test]
    fn realmachine55_pointer_adapter_ignores_other_events_without_mutation() {
        let (mut state, observed) = fixture();
        assert!(
            state
                .on_pointer_event(&WindowEvent::Focused(true), 2.0)
                .is_none()
        );
        assert!(state.egui_input.events.is_empty());
        assert!(phases(&observed).is_empty());
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn realmachine55_cursor_history_is_owned_by_each_root_and_child_state() {
        let (mut root, observed) = fixture();
        let child_id = ViewportId::from_hash_of("rm55-cursor-child");
        let mut child = State::new(
            root.egui_ctx.clone(),
            child_id,
            &NoDisplay,
            None,
            None,
            None,
        );
        dispatch(&mut root, &moved(40.0, 60.0));
        dispatch(&mut child, &moved(80.0, 100.0));
        for (state, expected) in [
            (&mut root, egui::pos2(20.0, 30.0)),
            (&mut child, egui::pos2(40.0, 50.0)),
        ] {
            dispatch(state, &left());
            dispatch(state, &entered());
            assert_eq!(
                primary_position(&dispatch(state, &mouse(true, MouseButton::Left))),
                Some(expected)
            );
        }
        assert_eq!(
            observed
                .lock()
                .unwrap()
                .iter()
                .map(|(id, _)| *id)
                .collect::<Vec<_>>(),
            vec![ViewportId::ROOT, child_id]
        );
    }

    fn phases(observed: &Observed) -> Vec<NormalizedPointerInput> {
        observed
            .lock()
            .unwrap()
            .iter()
            .map(|(_, phase)| *phase)
            .collect()
    }

    fn return_provenance(state: &State, provenance: egui::Id) {
        set_observer(
            &state.egui_ctx,
            Some(Arc::new(move |_, _, _| Some(provenance))),
        );
    }

    fn assert_provenance_before_start(events: &[Event], provenance: egui::Id) {
        let markers: Vec<_> = events
            .iter()
            .enumerate()
            .filter_map(|(index, event)| {
                matches!(event, Event::PointerInputProvenance(id) if *id == provenance)
                    .then_some(index)
            })
            .collect();
        assert_eq!(markers.len(), 1);
        assert!(matches!(
            events.get(markers[0] + 1),
            Some(
                Event::Touch {
                    phase: TouchPhase::Start,
                    ..
                } | Event::PointerButton {
                    button: PointerButton::Primary,
                    pressed: true,
                    ..
                }
            )
        ));
    }

    #[test]
    fn pointer_input_observer_provenance_some_tags_only_fresh_start_after_older_queued_input() {
        let (mut state, _) = fixture();
        state.pointer_pos_in_points = Some(egui::Pos2::ZERO);
        dispatch(&mut state, &mouse(true, MouseButton::Left));
        dispatch(&mut state, &mouse(false, MouseButton::Left));
        let old = state.egui_input.events.clone();
        let provenance = egui::Id::unique("fresh-owner");
        return_provenance(&state, provenance);
        let fresh = dispatch(&mut state, &mouse(true, MouseButton::Left));
        assert_eq!(&state.egui_input.events[..old.len()], old);
        assert!(
            matches!(fresh.first(), Some(Event::PointerInputProvenance(id)) if *id == provenance)
        );
        assert_provenance_before_start(&state.egui_input.events, provenance);
        dispatch(&mut state, &mouse(false, MouseButton::Left));
        assert_provenance_before_start(&state.egui_input.events, provenance);
    }

    #[test]
    fn timestamp_919_observer_keeps_time_provenance_button_order() {
        let (state, _) = fixture();
        let provenance = egui::Id::unique("timestamp-owner");
        return_provenance(&state, provenance);
        let mut events = vec![
            Event::PointerButtonTime {
                button: PointerButton::Primary,
                pressed: true,
                time: 0.25,
            },
            Event::PointerButton {
                pos: egui::pos2(20.0, 30.0),
                button: PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        observe(
            &state.egui_ctx,
            state.viewport_id,
            &mouse(true, MouseButton::Left),
            &mut events,
            0,
        );
        assert!(
            matches!(events.as_slice(), [Event::PointerButtonTime { .. }, Event::PointerInputProvenance(id), Event::PointerButton { .. }] if *id == provenance)
        );
        state
            .egui_ctx
            .run_ui(
                egui::RawInput {
                    time: Some(1.0),
                    input_clock: Some(1.0),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let edge = ui.input(|input| input.pointer.button_edges().next().unwrap());
                    assert_eq!(edge.time.input, Some(0.25));
                },
            )
            .drop_without_applying_deltas();
    }

    #[test]
    fn pointer_input_observer_provenance_tags_raw_touch_start_once_with_or_without_promotion() {
        for promoted in [false, true] {
            let (mut state, _) = fixture();
            let provenance = egui::Id::unique(("touch-owner", promoted));
            return_provenance(&state, provenance);
            if !promoted {
                let WindowEvent::Touch(owner) = touch(1, winit::event::TouchPhase::Started) else {
                    unreachable!()
                };
                state.pointer_touch = Some(owner);
            }
            let appended = dispatch(&mut state, &touch(2, winit::event::TouchPhase::Started));
            assert_provenance_before_start(&appended, provenance);
            assert!(matches!(
                appended.get(1),
                Some(Event::Touch {
                    phase: TouchPhase::Start,
                    ..
                })
            ));
            assert_eq!(
                appended
                    .iter()
                    .filter(|event| matches!(event, Event::PointerButton { pressed: true, .. }))
                    .count(),
                usize::from(promoted)
            );
        }
    }

    #[test]
    fn pointer_input_observer_provenance_some_without_raw_press_creates_no_marker() {
        let (mut state, _) = fixture();
        return_provenance(&state, egui::Id::unique("no-raw-press"));
        assert!(dispatch(&mut state, &mouse(true, MouseButton::Left)).is_empty());
        assert!(state.egui_input.events.is_empty());
    }

    #[test]
    fn pointer_input_observer_provenance_return_value_for_release_or_cancel_is_ignored() {
        let (mut state, _) = fixture();
        return_provenance(&state, egui::Id::unique("terminal-return"));
        for positioned in [true, false] {
            state.pointer_pos_in_points = positioned.then_some(egui::Pos2::ZERO);
            let events = dispatch(&mut state, &mouse(false, MouseButton::Left));
            assert!(
                !events
                    .iter()
                    .any(|event| matches!(event, Event::PointerInputProvenance(_)))
            );
        }
        for phase in [
            winit::event::TouchPhase::Ended,
            winit::event::TouchPhase::Cancelled,
        ] {
            let events = dispatch(&mut state, &touch(2, phase));
            assert!(
                !events
                    .iter()
                    .any(|event| matches!(event, Event::PointerInputProvenance(_)))
            );
        }
    }

    #[test]
    fn pointer_input_observer_provenance_survives_raw_take_append_and_prepended_key_release() {
        let (mut state, _) = fixture();
        let provenance = egui::Id::unique("take-append-owner");
        return_provenance(&state, provenance);
        state.pointer_pos_in_points = Some(egui::Pos2::ZERO);
        dispatch(&mut state, &mouse(true, MouseButton::Left));
        dispatch(&mut state, &mouse(false, MouseButton::Left));
        let produced = state.egui_input.events.clone();
        let drained = state.egui_input.take();
        assert!(state.egui_input.events.is_empty());
        assert_eq!(drained.events, produced);
        let (mut old_state, _) = fixture();
        old_state.pointer_pos_in_points = Some(egui::Pos2::ZERO);
        dispatch(&mut old_state, &mouse(true, MouseButton::Left));
        dispatch(&mut old_state, &mouse(false, MouseButton::Left));
        let mut retained = old_state.egui_input.take();
        let old_len = retained.events.len();
        retained.append(drained);
        retained.events.splice(
            0..0,
            [Event::Key {
                key: egui::Key::F12,
                physical_key: Some(egui::Key::F12),
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert_eq!(&retained.events[old_len + 1..], produced);
        assert_provenance_before_start(&retained.events, provenance);
        let replay = retained.clone();
        assert_eq!(replay.events, retained.events);
        assert_provenance_before_start(&replay.events, provenance);
    }

    #[test]
    fn pointer_input_observer_provenance_and_start_are_not_replayed_on_egui_discard_repass() {
        let (mut state, _) = fixture();
        let provenance = egui::Id::unique("discard-repass-owner");
        return_provenance(&state, provenance);
        state.pointer_pos_in_points = Some(egui::Pos2::ZERO);
        dispatch(&mut state, &mouse(true, MouseButton::Left));
        let mut passes = Vec::new();
        let output = state.egui_ctx.run_ui(state.egui_input.take(), |ui| {
            passes.push(ui.input(|input| input.events.clone()));
            if passes.len() == 1 {
                ui.ctx()
                    .request_discard("pointer provenance repass regression");
            }
        });
        output.drop_without_applying_deltas();
        assert_eq!(passes.len(), 2);
        assert_provenance_before_start(&passes[0], provenance);
        // Context::run_dyn takes volatile raw events on its first pass. A
        // discard pass reuses neither the start nor its provenance marker.
        assert!(!passes[1].iter().any(|event| matches!(
            event,
            Event::PointerInputProvenance(_)
                | Event::Touch {
                    phase: TouchPhase::Start,
                    ..
                }
                | Event::PointerButton {
                    button: PointerButton::Primary,
                    pressed: true,
                    ..
                }
        )));
    }

    #[test]
    fn pointer_input_observer_mouse_matches_real_primary_conversion() {
        let (mut state, observed) = fixture();
        state.pointer_pos_in_points = Some(egui::pos2(10.0, 20.0));
        for pressed in [true, false] {
            let appended = dispatch(&mut state, &mouse(pressed, MouseButton::Left));
            assert!(matches!(appended.as_slice(), [Event::PointerButton {
                button: PointerButton::Primary, pressed: actual, ..
            }] if *actual == pressed));
        }
        assert_eq!(
            phases(&observed),
            [
                NormalizedPointerInput::Pressed(PointerInputSource::Mouse),
                NormalizedPointerInput::Released(PointerInputSource::Mouse),
            ]
        );
    }

    #[test]
    fn pointer_input_observer_positionless_press_has_no_proof_but_owned_release_completes() {
        let (mut state, observed) = fixture();
        assert!(dispatch(&mut state, &mouse(true, MouseButton::Left)).is_empty());
        assert!(phases(&observed).is_empty());
        assert!(dispatch(&mut state, &mouse(false, MouseButton::Left)).is_empty());
        assert_eq!(
            phases(&observed),
            [NormalizedPointerInput::Cancelled(PointerInputSource::Mouse)]
        );
        state.pointer_pos_in_points = Some(egui::Pos2::ZERO);
        dispatch(&mut state, &mouse(true, MouseButton::Left));
        dispatch(&mut state, &left());
        assert!(matches!(
            dispatch(&mut state, &mouse(false, MouseButton::Left)).as_slice(),
            [Event::PointerButtonReleased {
                button: PointerButton::Primary,
                ..
            }]
        ));
        assert_eq!(
            phases(&observed),
            [
                NormalizedPointerInput::Cancelled(PointerInputSource::Mouse),
                NormalizedPointerInput::Pressed(PointerInputSource::Mouse),
                NormalizedPointerInput::Released(PointerInputSource::Mouse),
            ]
        );
    }

    #[test]
    fn pointer_input_observer_queued_old_events_cannot_prove_new_press() {
        let (mut state, observed) = fixture();
        state.pointer_pos_in_points = Some(egui::Pos2::ZERO);
        dispatch(&mut state, &mouse(true, MouseButton::Left));
        dispatch(&mut state, &mouse(false, MouseButton::Left));
        let old = state.egui_input.events.clone();
        observed.lock().unwrap().clear();
        state.pointer_pos_in_points = None;
        dispatch(&mut state, &mouse(true, MouseButton::Left));
        assert!(phases(&observed).is_empty());
        assert_eq!(state.egui_input.events, old);
    }

    #[test]
    fn pointer_input_observer_simulated_touch_remains_one_mouse_source() {
        let (mut state, observed) = fixture();
        state.simulate_touch_screen = true;
        state.pointer_pos_in_points = Some(egui::Pos2::ZERO);
        for pressed in [true, false] {
            let appended = dispatch(&mut state, &mouse(pressed, MouseButton::Left));
            assert!(
                appended
                    .iter()
                    .any(|event| matches!(event, Event::Touch { .. }))
            );
        }
        assert_eq!(
            phases(&observed),
            [
                NormalizedPointerInput::Pressed(PointerInputSource::Mouse),
                NormalizedPointerInput::Released(PointerInputSource::Mouse),
            ]
        );
    }

    #[test]
    fn pointer_input_observer_touch_promotion_does_not_duplicate_notification() {
        let (mut state, observed) = fixture();
        let start = dispatch(&mut state, &touch(7, winit::event::TouchPhase::Started));
        assert_eq!(
            start
                .iter()
                .filter(|event| matches!(event, Event::Touch { .. }))
                .count(),
            1
        );
        assert_eq!(
            start
                .iter()
                .filter(|event| matches!(event, Event::PointerButton { pressed: true, .. }))
                .count(),
            1
        );
        assert!(
            matches!(start.first(), Some(Event::Touch { pos, .. }) if *pos == egui::pos2(10.0, 20.0))
        );
        dispatch(&mut state, &touch(7, winit::event::TouchPhase::Moved));
        dispatch(&mut state, &touch(7, winit::event::TouchPhase::Ended));
        assert_eq!(
            phases(&observed),
            [
                NormalizedPointerInput::Pressed(PointerInputSource::Touch(7)),
                NormalizedPointerInput::Released(PointerInputSource::Touch(7)),
            ]
        );
    }

    #[test]
    fn pointer_input_observer_unpromoted_touch_has_its_own_phases() {
        let (mut state, observed) = fixture();
        let WindowEvent::Touch(owner) = touch(1, winit::event::TouchPhase::Started) else {
            unreachable!()
        };
        state.pointer_touch = Some(owner);
        for phase in [
            winit::event::TouchPhase::Started,
            winit::event::TouchPhase::Ended,
        ] {
            let appended = dispatch(&mut state, &touch(2, phase));
            assert!(matches!(appended.as_slice(), [Event::Touch { .. }]));
            assert_eq!(state.pointer_touch.map(|owner| owner.id), Some(1));
        }
        assert_eq!(
            phases(&observed),
            [
                NormalizedPointerInput::Pressed(PointerInputSource::Touch(2)),
                NormalizedPointerInput::Released(PointerInputSource::Touch(2)),
            ]
        );
    }

    #[test]
    fn pointer_input_observer_touch_cancel_is_terminal_with_or_without_promotion() {
        for promoted in [false, true] {
            let (mut state, observed) = fixture();
            if !promoted {
                let WindowEvent::Touch(owner) = touch(1, winit::event::TouchPhase::Started) else {
                    unreachable!()
                };
                state.pointer_touch = Some(owner);
            }
            dispatch(&mut state, &touch(2, winit::event::TouchPhase::Started));
            let appended = dispatch(&mut state, &touch(2, winit::event::TouchPhase::Cancelled));
            assert!(appended.iter().any(|event| matches!(
                event,
                Event::Touch {
                    phase: TouchPhase::Cancel,
                    ..
                }
            )));
            assert_eq!(
                phases(&observed),
                [
                    NormalizedPointerInput::Pressed(PointerInputSource::Touch(2)),
                    NormalizedPointerInput::Cancelled(PointerInputSource::Touch(2)),
                ]
            );
        }
    }

    #[test]
    fn pointer_input_observer_nonprimary_focus_and_motion_are_not_producers() {
        let (mut state, observed) = fixture();
        state.pointer_pos_in_points = Some(egui::Pos2::ZERO);
        for event in [
            mouse(true, MouseButton::Right),
            mouse(false, MouseButton::Right),
            WindowEvent::Focused(true),
            WindowEvent::Focused(false),
            WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position: PhysicalPosition::new(10.0, 20.0),
            },
            WindowEvent::Ime(winit::event::Ime::Disabled),
        ] {
            dispatch(&mut state, &event);
        }
        assert!(phases(&observed).is_empty());
    }

    #[test]
    fn pointer_input_observer_shared_context_retains_viewport_and_other_context_is_untouched() {
        let (mut root, observed) = fixture();
        let child_id = ViewportId::from_hash_of("pointer-observer-child");
        let mut child = State::new(
            root.egui_ctx.clone(),
            child_id,
            &NoDisplay,
            None,
            None,
            None,
        );
        let mut other = State::new(Context::default(), child_id, &NoDisplay, None, None, None);
        for state in [&mut root, &mut child, &mut other] {
            state.pointer_pos_in_points = Some(egui::Pos2::ZERO);
            dispatch(state, &mouse(true, MouseButton::Left));
        }
        assert_eq!(
            *observed.lock().unwrap(),
            [
                (
                    ViewportId::ROOT,
                    NormalizedPointerInput::Pressed(PointerInputSource::Mouse)
                ),
                (
                    child_id,
                    NormalizedPointerInput::Pressed(PointerInputSource::Mouse)
                ),
            ]
        );
    }

    #[test]
    fn pointer_input_observer_repeated_main_retirement_keeps_child_conversion() {
        let (mut root, observed) = fixture();
        let ctx = root.egui_ctx.clone();
        ctx.set_embed_viewports(false);
        let child_id = ViewportId::from_hash_of("rm55-surviving-client");
        let main_id = ViewportId::from_hash_of("rm55-main-viewer");
        ctx.run_ui(Default::default(), |ui| {
            ui.ctx()
                .show_viewport_deferred(child_id, Default::default(), |_, _| {});
        })
        .drop_without_applying_deltas();
        let registration = ctx.viewport_registration(child_id).unwrap();
        let mut child = State::new(ctx.clone(), child_id, &NoDisplay, None, None, None);
        child.on_cursor_moved_in_points(egui::pos2(50.0, 60.0));
        for _ in 0..3 {
            ctx.run_ui(Default::default(), |ui| {
                ui.ctx()
                    .show_viewport_deferred(child_id, Default::default(), |_, _| {});
                ui.ctx()
                    .show_viewport_deferred(main_id, Default::default(), |_, _| {});
            })
            .drop_without_applying_deltas();
            let _ = ctx.retire_viewport(main_id);
            assert_eq!(ctx.viewport_registration(child_id), Some(registration));
            for pressed in [true, false] {
                let events = dispatch(&mut child, &mouse(pressed, MouseButton::Left));
                assert!(events.iter().any(|event| matches!(event, Event::PointerButton { pressed: actual, .. } if *actual == pressed)));
            }
            // Normal RawInput consumption does not discard State cursor ownership.
            child.egui_input.take();
        }
        assert_eq!(phases(&observed).len(), 6);
        assert!(
            observed
                .lock()
                .unwrap()
                .iter()
                .all(|(id, _)| *id == child_id)
        );
        root.pointer_pos_in_points = Some(egui::Pos2::ZERO);
        set_observer(&ctx, None);
        // Missing observer is diagnostic only: the physical input is preserved.
        assert_eq!(
            dispatch(&mut root, &mouse(true, MouseButton::Left)).len(),
            1
        );
        assert_eq!(phases(&observed).len(), 6);
    }

    #[test]
    fn pointer_input_observer_callback_can_access_context_and_unregister_itself() {
        let (mut state, observed) = fixture();
        let sink = observed.clone();
        set_observer(
            &state.egui_ctx,
            Some(Arc::new(move |ctx, viewport, phase| {
                ctx.data_mut(|data| data.insert_temp(egui::Id::unique("observer-reentry"), 42_u32));
                set_observer(ctx, None);
                sink.lock().unwrap().push((viewport, phase));
                None
            })),
        );
        state.pointer_pos_in_points = Some(egui::Pos2::ZERO);
        dispatch(&mut state, &mouse(true, MouseButton::Left));
        dispatch(&mut state, &mouse(false, MouseButton::Left));
        assert_eq!(
            phases(&observed),
            [NormalizedPointerInput::Pressed(PointerInputSource::Mouse)]
        );
        assert_eq!(
            state
                .egui_ctx
                .data(|data| data.get_temp::<u32>(egui::Id::unique("observer-reentry"))),
            Some(42)
        );
    }

    fn touch_at(id: u64, phase: winit::event::TouchPhase, x: f64, y: f64) -> WindowEvent {
        let WindowEvent::Touch(mut touch) = touch(id, phase) else {
            unreachable!()
        };
        touch.location = PhysicalPosition::new(x, y);
        WindowEvent::Touch(touch)
    }

    fn touch_owner_1430_press_at(
        state: &mut State,
        button: MouseButton,
        position: Option<(i32, i32)>,
        scale: f32,
    ) -> Vec<Event> {
        let before = state.egui_input.events.len();
        let _ = state
            .on_pointer_event_with_button_position(
                &mouse(true, button),
                scale,
                position.map(|(x, y)| {
                    (
                        PhysicalPosition::new(x, y),
                        winit::dpi::PhysicalSize::new(400, 300),
                    )
                }),
            )
            .unwrap();
        state.egui_input.events[before..].to_vec()
    }

    fn touch_owner_1430_pass(state: &mut State) {
        let ctx = state.egui_ctx.clone();
        ctx.run_ui(state.egui_input.take(), |_| {})
            .drop_without_applying_deltas();
    }

    #[test]
    fn touch_owner_1430_mouse_motion_cannot_move_or_remove_finger() {
        use winit::event::TouchPhase as P;
        for stray in [moved(160.0, 180.0), entered(), left()] {
            let (mut state, _) = fixture();
            dispatch(&mut state, &moved(100.0, 120.0));
            dispatch(&mut state, &touch(1, P::Started));
            let before = state.egui_input.events.clone();
            let response = state.on_pointer_event(&stray, 2.0).unwrap();
            assert!(!response.repaint, "{stray:?}");
            assert_eq!(state.egui_input.events, before, "{stray:?}");
            assert_eq!(
                state.pointer_pos_in_points,
                Some(egui::pos2(10.0, 20.0)),
                "{stray:?}"
            );
            #[cfg(target_os = "windows")]
            {
                let expected = if let WindowEvent::CursorMoved { position, .. } = stray {
                    position
                } else {
                    PhysicalPosition::new(100.0, 120.0)
                };
                assert_eq!(state.last_cursor_position_in_pixels, Some(expected));
            }
            let end = dispatch(&mut state, &touch(1, P::Ended));
            assert!(
                matches!(end.as_slice(), [Event::Touch { phase: TouchPhase::End, .. }, Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, .. }, Event::PointerGone] if *pos == egui::pos2(10.0, 20.0)),
                "{stray:?}: {end:?}"
            );
            assert!(state.pointer_touch.is_none());
        }
    }

    #[test]
    fn touch_owner_1430_press_recovers_only_its_own_in_bounds_pixels() {
        use winit::event::TouchPhase as P;
        for button in [MouseButton::Left, MouseButton::Right] {
            for (position, scale, expected) in [
                (Some((300, 200)), 2.0, Some(egui::pos2(150.0, 100.0))),
                (Some((399, 299)), 4.0, Some(egui::pos2(99.75, 74.75))),
                (Some((0, 0)), 4.0, Some(egui::Pos2::ZERO)),
                (None, 2.0, None),
                (Some((-1, 10)), 2.0, None),
                (Some((10, -1)), 2.0, None),
                (Some((400, 20)), 2.0, None),
                (Some((20, 300)), 2.0, None),
            ] {
                let (mut state, _) = fixture();
                dispatch(&mut state, &moved(80.0, 90.0));
                dispatch(&mut state, &touch(1, P::Started));
                dispatch(&mut state, &touch(1, P::Ended));
                touch_owner_1430_pass(&mut state);
                let events = touch_owner_1430_press_at(&mut state, button, position, scale);
                let case = format!("{button:?} {position:?} scale={scale}");
                if let Some(expected) = expected {
                    assert!(
                        matches!(events.as_slice(), [Event::PointerMoved(moved), Event::PointerButton { pos, button: pressed, pressed: true, .. }] if *moved == expected && *pos == expected && Some(*pressed) == crate::translate_mouse_button(button)),
                        "{case}: {events:?}"
                    );
                } else {
                    assert!(events.is_empty(), "{case}: {events:?}");
                }
                #[cfg(target_os = "windows")]
                assert_eq!(
                    state.last_cursor_position_in_pixels,
                    Some(PhysicalPosition::new(80.0, 90.0)),
                    "{case}"
                );
            }
        }
    }

    #[test]
    fn touch_owner_1430_mouse_only_first_press_uses_proven_client_position() {
        for button in [MouseButton::Left, MouseButton::Right] {
            let (mut state, _) = fixture();
            assert!(state.pointer_pos_in_points.is_none());
            let pos = egui::pos2(80.0, 60.0);
            let events = touch_owner_1430_press_at(&mut state, button, Some((160, 120)), 2.0);
            assert_eq!(
                events,
                [
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: crate::translate_mouse_button(button).unwrap(),
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                "{button:?}"
            );
            #[cfg(target_os = "windows")]
            assert!(state.last_cursor_position_in_pixels.is_none(), "{button:?}");
        }
    }

    #[test]
    fn touch_owner_1430_mouse_only_outside_press_preserves_old_delivery() {
        for moved_first in [false, true] {
            let (mut state, _) = fixture();
            dispatch(&mut state, &moved(50.0, 60.0));
            dispatch(&mut state, &mouse(true, MouseButton::Right));
            let outside = moved(-40.0, 60.0);
            for event in if moved_first {
                [outside, left()]
            } else {
                [left(), outside]
            } {
                dispatch(&mut state, &event);
            }
            let appended =
                touch_owner_1430_press_at(&mut state, MouseButton::Left, Some((-40, 60)), 2.0);
            if moved_first {
                assert!(appended.is_empty(), "moved then left: {appended:?}");
            } else {
                assert_eq!(
                    appended,
                    [Event::PointerButton {
                        pos: egui::pos2(-20.0, 30.0),
                        button: PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    "left then moved"
                );
            }
        }
    }

    #[test]
    fn touch_owner_1430_mouse_holds_end_before_touch_in_both_release_orders() {
        use winit::event::TouchPhase as P;
        for button in [MouseButton::Left, MouseButton::Right] {
            for touch_first in [false, true] {
                let (mut state, _) = fixture();
                dispatch(&mut state, &moved(90.0, 100.0));
                dispatch(&mut state, &mouse(true, button));
                touch_owner_1430_pass(&mut state);
                let start = dispatch(&mut state, &touch(1, P::Started));
                assert!(
                    matches!(start.as_slice(), [Event::PointerButtonReleased { button: released, .. }, Event::Touch { phase: TouchPhase::Start, .. }, Event::PointerMoved(_), Event::PointerButton { pressed: true, .. }] if Some(*released) == crate::translate_mouse_button(button)),
                    "{button:?} touch_first={touch_first}: {start:?}"
                );
                assert!(state.forwarded_mouse_buttons.iter().all(Option::is_none));
                assert!(dispatch(&mut state, &moved(300.0, 200.0)).is_empty());
                assert!(dispatch(&mut state, &left()).is_empty());
                if touch_first {
                    dispatch(&mut state, &touch(1, P::Ended));
                }
                assert!(
                    dispatch(&mut state, &mouse(false, button)).is_empty(),
                    "{button:?} touch_first={touch_first}"
                );
                if !touch_first {
                    dispatch(&mut state, &touch(1, P::Ended));
                }
                touch_owner_1430_pass(&mut state);
                assert!(
                    !state.egui_ctx.input(|i| i.pointer.any_down()),
                    "{button:?} touch_first={touch_first}"
                );
            }
        }
    }

    #[test]
    fn touch_owner_1430_touch_takeover_cancels_observed_mouse_before_new_press() {
        use NormalizedPointerInput::{Cancelled, Pressed};
        use PointerInputSource::{Mouse, Touch};
        use winit::event::TouchPhase as P;
        for button in [MouseButton::Left, MouseButton::Right] {
            for case in ["queued", "delivered", "reset"] {
                let (mut state, observed) = fixture();
                dispatch(&mut state, &moved(90.0, 100.0));
                dispatch(&mut state, &mouse(true, button));
                if case != "queued" {
                    touch_owner_1430_pass(&mut state);
                }
                if case == "reset" {
                    state
                        .egui_ctx
                        .input_mut(|i| i.pointer = egui::PointerState::default());
                }
                let start = dispatch(&mut state, &touch(1, P::Started));
                let expected = if button == MouseButton::Left {
                    vec![Pressed(Mouse), Cancelled(Mouse), Pressed(Touch(1))]
                } else {
                    vec![Pressed(Touch(1))]
                };
                assert_eq!(phases(&observed), expected, "{button:?} {case}");
                if case == "reset" {
                    assert!(
                        matches!(
                            start.first(),
                            Some(Event::Touch {
                                phase: TouchPhase::Start,
                                ..
                            })
                        ),
                        "{button:?} {case}: {start:?}"
                    );
                    assert!(
                        !start
                            .iter()
                            .any(|event| matches!(event, Event::PointerButtonReleased { .. })),
                        "{button:?} {case}"
                    );
                } else {
                    assert!(
                        matches!(start.as_slice(), [Event::PointerButtonReleased { button: released, .. }, Event::Touch { phase: TouchPhase::Start, .. }, Event::PointerMoved(_), Event::PointerButton { pressed: true, .. }] if Some(*released) == crate::translate_mouse_button(button)),
                        "{button:?} {case}: {start:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn touch_owner_1430_prior_mouse_hold_uses_effective_egui_state() {
        use winit::event::TouchPhase as P;
        for case in [
            "queued press",
            "delivered press",
            "reset after drag",
            "queued release",
        ] {
            let (mut state, _) = fixture();
            dispatch(&mut state, &moved(90.0, 100.0));
            dispatch(&mut state, &mouse(true, MouseButton::Left));
            if case != "queued press" {
                touch_owner_1430_pass(&mut state);
            }
            if case == "reset after drag" {
                state
                    .egui_ctx
                    .input_mut(|i| i.pointer = egui::PointerState::default());
            } else if case == "queued release" {
                // The hold can outlive a pointer reset or a positionless terminal.
                state.egui_input.events.push(Event::PointerButtonReleased {
                    button: PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let start = dispatch(&mut state, &touch(1, P::Started));
            assert_eq!(
                start
                    .iter()
                    .filter(|e| matches!(e, Event::PointerButtonReleased { .. }))
                    .count(),
                usize::from(matches!(case, "queued press" | "delivered press")),
                "{case}: {start:?}"
            );
            assert!(
                state.forwarded_mouse_buttons.iter().all(Option::is_none),
                "{case}"
            );
        }
    }

    #[test]
    fn touch_owner_1430_right_capture_exit_and_reentry_cannot_leave_primary_down() {
        use winit::event::TouchPhase as P;
        let (mut state, _) = fixture();
        for event in [
            moved(90.0, 100.0),
            mouse(true, MouseButton::Right),
            touch(1, P::Started),
            left(),
            moved(-20.0, 30.0),
            mouse(false, MouseButton::Right),
            entered(),
            moved(80.0, 100.0),
            touch(1, P::Ended),
        ] {
            dispatch(&mut state, &event);
        }
        touch_owner_1430_pass(&mut state);
        assert!(!state.egui_ctx.input(|i| i.pointer.any_down()));
    }

    #[test]
    fn touch_owner_1430_same_batch_terminal_prevents_position_recovery() {
        use winit::event::TouchPhase as P;
        for phase in [P::Ended, P::Cancelled] {
            let (mut state, observed) = fixture();
            dispatch(&mut state, &moved(100.0, 100.0));
            dispatch(&mut state, &touch(1, P::Started));
            dispatch(&mut state, &touch(1, phase));
            let before = state.egui_input.events.clone();
            assert!(
                touch_owner_1430_press_at(&mut state, MouseButton::Left, Some((200, 150)), 2.0)
                    .is_empty(),
                "{phase:?}"
            );
            assert_eq!(state.egui_input.events, before, "{phase:?}");
            assert_eq!(phases(&observed).len(), 2, "{phase:?}");
            touch_owner_1430_pass(&mut state);
            let events =
                touch_owner_1430_press_at(&mut state, MouseButton::Left, Some((200, 150)), 2.0);
            assert_eq!(
                primary_position(&events),
                Some(egui::pos2(100.0, 75.0)),
                "{phase:?}"
            );
        }
    }

    #[test]
    fn touch_owner_1430_missing_end_cancel_release_and_new_mouse_observation() {
        use winit::event::TouchPhase as P;
        for button in [MouseButton::Left, MouseButton::Right] {
            for have_position in [false, true] {
                let case = format!("{button:?} position={have_position}");
                let (mut state, observed) = fixture();
                dispatch(&mut state, &moved(200.0, 200.0));
                dispatch(&mut state, &touch(1, P::Started));
                dispatch(&mut state, &touch_at(1, P::Moved, 30.0, 50.0));
                let appended = touch_owner_1430_press_at(
                    &mut state,
                    button,
                    have_position.then_some((260, 200)),
                    2.0,
                );
                let expected_len = if have_position { 5 } else { 3 };
                assert_eq!(appended.len(), expected_len, "{case}: {appended:?}");
                assert!(
                    matches!(&appended[..3], [Event::Touch { id, phase: TouchPhase::Cancel, pos, .. }, Event::PointerGone, Event::PointerButtonReleased { button: PointerButton::Primary, .. }] if id.0 == 1 && *pos == egui::pos2(15.0, 25.0)),
                    "{case}: {appended:?}"
                );
                let mut expected = vec![
                    NormalizedPointerInput::Pressed(PointerInputSource::Touch(1)),
                    NormalizedPointerInput::Cancelled(PointerInputSource::Touch(1)),
                ];
                if have_position {
                    assert!(
                        matches!(&appended[3..], [Event::PointerMoved(pos), Event::PointerButton { pos: pressed, button: actual, pressed: true, .. }] if *pos == egui::pos2(130.0, 100.0) && *pressed == *pos && Some(*actual) == crate::translate_mouse_button(button)),
                        "{case}: {appended:?}"
                    );
                }
                if have_position && button == MouseButton::Left {
                    expected.push(NormalizedPointerInput::Pressed(PointerInputSource::Mouse));
                }
                assert_eq!(phases(&observed), expected, "{case}");
                assert!(state.pointer_touch.is_none());
                if have_position {
                    dispatch(&mut state, &mouse(false, button));
                }
                // A delayed native End follows the existing reopened gate, with no owner.
                let late_end = dispatch(&mut state, &touch(1, P::Ended));
                assert!(state.pointer_touch.is_none(), "{case}");
                if have_position {
                    assert!(
                        matches!(late_end.as_slice(), [Event::Touch { phase: TouchPhase::End, .. }, Event::PointerButton { button: PointerButton::Primary, pressed: false, pos, .. }, Event::PointerGone] if *pos == egui::pos2(130.0, 100.0)),
                        "{case}: delayed End {late_end:?}"
                    );
                } else {
                    assert!(
                        matches!(
                            late_end.as_slice(),
                            [
                                Event::Touch {
                                    phase: TouchPhase::End,
                                    ..
                                },
                                Event::PointerGone
                            ]
                        ),
                        "{case}: delayed End {late_end:?}"
                    );
                    dispatch(&mut state, &moved(180.0, 160.0));
                    let mouse_press = dispatch(&mut state, &mouse(true, MouseButton::Left));
                    assert_eq!(
                        primary_position(&mouse_press),
                        Some(egui::pos2(90.0, 80.0)),
                        "{case}: mouse works after a positionless takeover"
                    );
                    dispatch(&mut state, &mouse(false, MouseButton::Left));
                }
                touch_owner_1430_pass(&mut state);
                let next = dispatch(&mut state, &touch(2, P::Started));
                assert_eq!(
                    primary_position(&next),
                    Some(egui::pos2(10.0, 20.0)),
                    "{case}"
                );
            }
        }
    }

    #[test]
    fn touch_owner_1430_preparation_precedes_timestamp_and_observer_marker() {
        use winit::event::TouchPhase as P;
        for marker in [false, true] {
            for time in [None, Some(0.5)] {
                let (mut state, observed) = fixture();
                let provenance = egui::Id::unique("touch_owner_1430");
                if marker {
                    let sink = observed.clone();
                    set_observer(
                        &state.egui_ctx,
                        Some(Arc::new(move |_, viewport, input| {
                            sink.lock().unwrap().push((viewport, input));
                            Some(provenance)
                        })),
                    );
                }
                dispatch(&mut state, &touch(1, P::Started));
                let before = state.egui_input.events.len();
                let _ = state
                    .on_pointer_event_with_button_data(
                        &mouse(true, MouseButton::Left),
                        2.0,
                        Some((
                            PhysicalPosition::new(220, 200),
                            winit::dpi::PhysicalSize::new(400, 300),
                        )),
                        time,
                    )
                    .unwrap();
                let appended = &state.egui_input.events[before..];
                let mut expected = vec![
                    Event::Touch {
                        device_id: egui::TouchDeviceId(egui::epaint::util::hash(DeviceId::dummy())),
                        id: egui::TouchId(1),
                        phase: TouchPhase::Cancel,
                        pos: egui::pos2(10.0, 20.0),
                        force: None,
                    },
                    Event::PointerGone,
                    Event::PointerButtonReleased {
                        button: PointerButton::Primary,
                        modifiers: egui::Modifiers::NONE,
                    },
                    Event::PointerMoved(egui::pos2(110.0, 100.0)),
                ];
                if let Some(time) = time {
                    expected.push(Event::PointerButtonTime {
                        button: PointerButton::Primary,
                        pressed: true,
                        time,
                    });
                }
                if marker {
                    expected.push(Event::PointerInputProvenance(provenance));
                }
                expected.push(Event::PointerButton {
                    pos: egui::pos2(110.0, 100.0),
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                });
                assert_eq!(appended, expected, "marker={marker} time={time:?}");
                assert_eq!(
                    phases(&observed),
                    [
                        NormalizedPointerInput::Pressed(PointerInputSource::Touch(1)),
                        NormalizedPointerInput::Cancelled(PointerInputSource::Touch(1)),
                        NormalizedPointerInput::Pressed(PointerInputSource::Mouse)
                    ],
                    "marker={marker} time={time:?}"
                );
            }
        }
    }

    #[test]
    fn touch_owner_1430_two_states_keep_independent_pointer_owners() {
        use winit::event::TouchPhase as P;
        let (mut root, observed) = fixture();
        let child_id = ViewportId::from_hash_of("touch_owner_1430_child");
        let mut child = State::new(
            root.egui_ctx.clone(),
            child_id,
            &NoDisplay,
            None,
            None,
            None,
        );
        dispatch(&mut root, &touch(1, P::Started));
        let root_events = root.egui_input.events.clone();
        assert!(!dispatch(&mut child, &moved(100.0, 110.0)).is_empty());
        assert_eq!(
            primary_position(&dispatch(&mut child, &mouse(true, MouseButton::Left))),
            Some(egui::pos2(50.0, 55.0))
        );
        dispatch(&mut child, &mouse(false, MouseButton::Left));
        assert_eq!(root.egui_input.events, root_events);
        assert!(dispatch(&mut root, &left()).is_empty());
        dispatch(&mut root, &touch(1, P::Ended));
        assert_eq!(
            observed
                .lock()
                .unwrap()
                .iter()
                .map(|(v, _)| *v)
                .collect::<Vec<_>>(),
            [ViewportId::ROOT, child_id, child_id, ViewportId::ROOT]
        );
    }

    #[test]
    fn touch_owner_1430_second_contact_keeps_the_existing_promotion_gate() {
        use winit::event::TouchPhase as P;
        let (mut state, _) = fixture();
        dispatch(&mut state, &touch(1, P::Started));
        for phase in [P::Started, P::Moved] {
            let events = dispatch(&mut state, &touch_at(2, phase, 120.0, 140.0));
            assert!(
                matches!(events.as_slice(), [Event::Touch { .. }]),
                "{phase:?}: {events:?}"
            );
            assert_eq!(
                state.pointer_touch.map(|owner| owner.id),
                Some(1),
                "{phase:?}"
            );
        }
        dispatch(&mut state, &touch(1, P::Ended));
        let moved = dispatch(&mut state, &touch_at(2, P::Moved, 130.0, 150.0));
        assert!(
            matches!(moved.as_slice(), [Event::Touch { phase: TouchPhase::Move, .. }, Event::PointerMoved(pos)] if *pos == egui::pos2(65.0, 75.0)),
            "{moved:?}"
        );
        assert!(state.pointer_touch.is_none());
        let end = dispatch(&mut state, &touch_at(2, P::Ended, 130.0, 150.0));
        assert!(
            matches!(end.as_slice(), [Event::Touch { phase: TouchPhase::End, .. }, Event::PointerButton { button: PointerButton::Primary, pressed: false, pos, .. }, Event::PointerGone] if *pos == egui::pos2(65.0, 75.0)),
            "{end:?}"
        );
    }

    #[test]
    fn touch_owner_1430_touch_releases_all_mouse_buttons_in_its_own_viewport() {
        use winit::event::TouchPhase as P;
        let (root, _) = fixture();
        let ctx = root.egui_ctx.clone();
        ctx.set_embed_viewports(false);
        let child_id = ViewportId::from_hash_of("touch_owner_1430_child_holds");
        let mut child = State::new(ctx.clone(), child_id, &NoDisplay, None, None, None);
        let buttons = [
            MouseButton::Left,
            MouseButton::Right,
            MouseButton::Middle,
            MouseButton::Back,
            MouseButton::Forward,
        ];
        dispatch(&mut child, &moved(100.0, 110.0));
        for button in buttons {
            dispatch(&mut child, &mouse(true, button));
        }
        // Deliver the child presses to its own viewport. The root remains idle.
        let mut raw = child.egui_input.take();
        raw.viewport_id = child_id;
        raw.viewports.entry(child_id).or_default().parent = Some(ViewportId::ROOT);
        ctx.run_ui(raw, |_| {}).drop_without_applying_deltas();
        assert!(!ctx.input_for(ViewportId::ROOT, |input| input.pointer.any_down()));
        for button in buttons {
            let translated = crate::translate_mouse_button(button).unwrap();
            assert!(
                ctx.input_for(child_id, |input| input.pointer.button_down(translated)),
                "child {button:?} must be held"
            );
        }
        let start = dispatch(&mut child, &touch(1, P::Started));
        let released: Vec<_> = start
            .iter()
            .filter_map(|event| match event {
                Event::PointerButtonReleased { button, .. } => Some(*button),
                _ => None,
            })
            .collect();
        assert_eq!(
            released,
            buttons.map(|b| crate::translate_mouse_button(b).unwrap())
        );
        assert!(matches!(
            &start[buttons.len()],
            Event::Touch {
                phase: TouchPhase::Start,
                ..
            }
        ));
        assert!(child.forwarded_mouse_buttons.iter().all(Option::is_none));
        assert!(root.egui_input.events.is_empty());
        for button in buttons {
            assert!(
                dispatch(&mut child, &mouse(false, button)).is_empty(),
                "child {button:?} released during touch"
            );
        }
        dispatch(&mut child, &touch(1, P::Ended));
        let mut raw = child.egui_input.take();
        raw.viewport_id = child_id;
        raw.viewports.entry(child_id).or_default().parent = Some(ViewportId::ROOT);
        ctx.run_ui(raw, |_| {}).drop_without_applying_deltas();
        assert!(!ctx.input_for(child_id, |input| input.pointer.any_down()));
        assert!(!ctx.input_for(ViewportId::ROOT, |input| input.pointer.any_down()));
    }

    fn touch_owner_1430_widgets(state: &mut State, time: f64) -> (egui::Response, egui::Response) {
        let a = egui::Rect::from_min_max(egui::pos2(10.0, 10.0), egui::pos2(60.0, 60.0));
        let b = egui::Rect::from_min_max(egui::pos2(100.0, 10.0), egui::pos2(160.0, 60.0));
        let ctx = state.egui_ctx.clone();
        let mut raw = state.egui_input.take();
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(200.0, 100.0),
        ));
        raw.time = Some(time);
        let mut responses = None;
        ctx.run_ui(raw, |ui| {
            responses = Some((
                ui.interact(
                    a,
                    egui::Id::new("touch_owner_1430_a"),
                    egui::Sense::click_and_drag(),
                ),
                ui.interact(b, egui::Id::new("touch_owner_1430_b"), egui::Sense::click()),
            ));
        })
        .drop_without_applying_deltas();
        responses.unwrap()
    }

    #[test]
    fn touch_owner_1430_egui_old_finger_click_or_drag_cannot_reach_new_mouse_target() {
        use winit::event::TouchPhase as P;
        for dragging in [false, true] {
            let (mut state, _) = fixture();
            touch_owner_1430_widgets(&mut state, 0.0);
            touch_owner_1430_widgets(&mut state, 0.01);
            dispatch(&mut state, &touch_at(1, P::Started, 50.0, 50.0));
            let (a, _) = touch_owner_1430_widgets(&mut state, 0.02);
            assert!(a.is_pointer_button_down_on(), "dragging={dragging}");
            if dragging {
                dispatch(&mut state, &touch_at(1, P::Moved, 100.0, 100.0));
                let (a, _) = touch_owner_1430_widgets(&mut state, 0.03);
                assert!(a.dragged(), "old drag must start");
            }
            touch_owner_1430_press_at(&mut state, MouseButton::Left, Some((260, 60)), 2.0);
            let (a, b) = touch_owner_1430_widgets(&mut state, 0.04);
            assert!(!a.clicked() && !b.clicked(), "dragging={dragging}");
            if dragging {
                assert!(a.drag_stopped());
                assert_eq!(a.drag_stopped_pos(), None);
            }
            dispatch(&mut state, &mouse(false, MouseButton::Left));
            let (a, b) = touch_owner_1430_widgets(&mut state, 0.06);
            assert!(
                !a.clicked() && b.clicked(),
                "dragging={dragging}: A={a:?}, B={b:?}"
            );
        }
    }

    #[test]
    fn touch_owner_1430_egui_late_finger_release_cannot_click_held_right_mouse_target() {
        use winit::event::TouchPhase as P;
        let (mut state, _) = fixture();
        touch_owner_1430_widgets(&mut state, 0.0);
        touch_owner_1430_widgets(&mut state, 0.01);
        dispatch(&mut state, &touch_at(1, P::Started, 50.0, 50.0));
        let (a, _) = touch_owner_1430_widgets(&mut state, 0.02);
        assert!(
            a.is_pointer_button_down_on(),
            "finger owns A before takeover"
        );
        touch_owner_1430_press_at(&mut state, MouseButton::Right, Some((260, 60)), 2.0);
        let (a, b) = touch_owner_1430_widgets(&mut state, 0.04);
        assert!(!a.clicked() && !a.secondary_clicked());
        assert!(
            b.is_pointer_button_down_on(),
            "right mouse owns B after takeover"
        );
        assert!(state.egui_ctx.input(|i| i.pointer.secondary_down()));
        assert!(!state.egui_ctx.input(|i| i.pointer.primary_down()));
        // The reopened touch gate still translates the late End into a positioned
        // primary release at B, although only the secondary button is held there.
        let events = dispatch(&mut state, &touch_at(1, P::Ended, 50.0, 50.0));
        assert!(
            matches!(events.as_slice(), [Event::Touch { phase: TouchPhase::End, .. }, Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, .. }, Event::PointerGone] if *pos == egui::pos2(130.0, 30.0)),
            "{events:?}"
        );
        let (a, b) = touch_owner_1430_widgets(&mut state, 0.06);
        assert!(!a.clicked() && !a.secondary_clicked());
        assert!(
            !b.clicked() && !b.secondary_clicked(),
            "late finger End clicked B: {b:?}"
        );
        assert!(!state.egui_ctx.input(|i| i.pointer.any_click()));
    }

    #[test]
    fn touch_owner_1430_egui_held_left_release_still_clicks_with_right_held() {
        let (mut state, _) = fixture();
        touch_owner_1430_widgets(&mut state, 0.0);
        touch_owner_1430_widgets(&mut state, 0.01);
        dispatch(&mut state, &moved(260.0, 60.0));
        dispatch(&mut state, &mouse(true, MouseButton::Right));
        dispatch(&mut state, &mouse(true, MouseButton::Left));
        let (_, b) = touch_owner_1430_widgets(&mut state, 0.02);
        assert!(b.is_pointer_button_down_on());
        assert!(
            state
                .egui_ctx
                .input(|i| i.pointer.primary_down() && i.pointer.secondary_down())
        );
        dispatch(&mut state, &mouse(false, MouseButton::Left));
        let (_, b) = touch_owner_1430_widgets(&mut state, 0.04);
        assert!(b.clicked() && !b.secondary_clicked(), "{b:?}");
        assert!(
            state
                .egui_ctx
                .input(|i| !i.pointer.primary_down() && i.pointer.secondary_down())
        );
    }

    #[test]
    fn touch_owner_1430_egui_old_right_click_cannot_receive_finger_release() {
        use winit::event::TouchPhase as P;
        let (mut state, _) = fixture();
        touch_owner_1430_widgets(&mut state, 0.0);
        touch_owner_1430_widgets(&mut state, 0.01);
        dispatch(&mut state, &moved(50.0, 50.0));
        dispatch(&mut state, &mouse(true, MouseButton::Right));
        let (a, _) = touch_owner_1430_widgets(&mut state, 0.02);
        assert!(a.is_pointer_button_down_on());
        dispatch(&mut state, &touch_at(1, P::Started, 260.0, 60.0));
        dispatch(&mut state, &moved(50.0, 60.0));
        touch_owner_1430_widgets(&mut state, 0.03);
        dispatch(&mut state, &touch_at(1, P::Ended, 260.0, 60.0));
        let (a, b) = touch_owner_1430_widgets(&mut state, 0.04);
        assert!(!a.clicked_by(PointerButton::Primary) && !a.clicked_by(PointerButton::Secondary));
        assert!(b.clicked());
        assert!(dispatch(&mut state, &mouse(false, MouseButton::Right)).is_empty());
        touch_owner_1430_widgets(&mut state, 0.05);
        assert!(!state.egui_ctx.input(|i| i.pointer.any_down()));
    }
}
