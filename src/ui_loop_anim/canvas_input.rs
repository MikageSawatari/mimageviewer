//! Sequential transport. Dispatch each sample before considering the next one;
//! only the dispatcher can accept a press against its current canvas transform.
use super::*;
use crate::app::canvas_gesture::CanvasPointerInput as I;
use crate::keymap::KeyAction;

const BUTTONS: [egui::PointerButton; 2] =
    [egui::PointerButton::Primary, egui::PointerButton::Middle];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct PointerScope {
    pub slot: SlotId,
    pub tool: crate::app::LocalAdjustMaskTool,
    pub target: crate::app::LocalAdjustMaskEditTarget,
    pub mask_active: bool,
}

#[derive(Clone)]
pub(super) struct PointerOwner {
    frame: Option<u64>,
    captures: [Option<Capture>; 2],
    focused: bool,
    position: Option<egui::Pos2>,
}
impl Default for PointerOwner {
    fn default() -> Self {
        Self {
            frame: None,
            captures: [None, None],
            focused: true,
            position: None,
        }
    }
}
// Dispatch resolves a line press using the transform at that exact sample.
// The transport owns the resulting work point until its matching release.
pub(super) struct PressAcceptance {
    pub accepted: bool,
    pub line_origin: Option<[f32; 2]>,
}
impl From<bool> for PressAcceptance {
    fn from(accepted: bool) -> Self {
        Self {
            accepted,
            line_origin: None,
        }
    }
}

#[derive(Clone)]
struct Capture {
    pressed_at: egui::EdgeTime,
    line_origin: Option<[f32; 2]>,
    origin: egui::Pos2,
    moved: bool,
    scope: PointerScope,
    position: egui::Pos2,
    modifiers: egui::Modifiers,
}
impl PointerOwner {
    // Child phases do not dispatch canvas input. Retain their final observation
    // so the first wheel after returning cannot use an old editing position.
    pub(super) fn observe_position(&mut self, ctx: &egui::Context) {
        self.position = ctx.input(|i| i.pointer.latest_pos());
    }
    pub(super) fn processed(&self, frame: u64) -> bool {
        self.frame == Some(frame)
    }
    pub(super) fn cancel(&mut self) {
        self.captures = [None, None];
    }
    pub(super) fn captured(&self, button: egui::PointerButton) -> bool {
        BUTTONS
            .iter()
            .position(|b| *b == button)
            .is_some_and(|index| self.captures[index].is_some())
    }
    // Retire only this stream, without emitting a release or touching a pan
    // owned by another button. Its later physical release has no recipient.
    pub(super) fn cancel_button(&mut self, button: egui::PointerButton) {
        if let Some(index) = BUTTONS.iter().position(|b| *b == button) {
            self.captures[index] = None;
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct ViewHolds {
    pub pan: bool,
    pub scrub: bool,
}
pub(super) enum Sample {
    Pointer {
        button: egui::PointerButton,
        input: I,
        click_count: Option<u32>,
        edge_time: Option<egui::EdgeTime>,
        long_press: bool,
        dragged: bool,
        line_origin: Option<[f32; 2]>,
        holds: ViewHolds,
    },
    Wheel {
        brush_notches: Option<f32>,
        position: Option<egui::Pos2>,
        input: crate::wheel_input::WheelInput,
        ordinal: u32,
    },
}

// Opt-in test observation of the actual dispatched release. Keep it across
// layout passes: egui clears pointer_events when it begins another pass.
#[cfg(test)]
const TEST_RELEASES: &str = "loop_canvas_dispatched_releases";

#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TestRelease {
    pub button: egui::PointerButton,
    pub click_count: Option<u32>,
    pub dragged: bool,
}

#[cfg(test)]
pub(super) fn begin_test_releases(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(TEST_RELEASES), Vec::<TestRelease>::new()));
}

#[cfg(test)]
pub(super) fn take_test_releases(ctx: &egui::Context) -> Vec<TestRelease> {
    ctx.data_mut(|d| d.remove_temp(egui::Id::unique(TEST_RELEASES)))
        .unwrap_or_default()
}

#[cfg(test)]
fn record_test_release(ctx: &egui::Context, sample: &Sample) {
    let Sample::Pointer {
        button,
        input,
        click_count,
        dragged,
        ..
    } = sample
    else {
        return;
    };
    if !input.released() {
        return;
    }
    ctx.data_mut(|d| {
        let id = egui::Id::unique(TEST_RELEASES);
        if let Some(mut releases) = d.remove_temp::<Vec<TestRelease>>(id) {
            releases.push(TestRelease {
                button: *button,
                click_count: *click_count,
                dragged: *dragged,
            });
            d.insert_temp(id, releases);
        }
    });
}

impl ViewHolds {
    fn read(ctx: &egui::Context, keymap: &crate::keymap::Keymap) -> Self {
        // Match the released adjustment canvas: one effective KeyHold level
        // per frame, with the keymap's physical slot and modifier semantics.
        let permit = crate::keyboard_input::focused_key_state_permit(ctx);
        Self {
            pan: permit.is_some_and(|p| keymap.key_held_action(ctx, p, KeyAction::LaSpacePan)),
            scrub: permit
                .is_some_and(|p| keymap.key_held_action(ctx, p, KeyAction::LaScrubZoomHold)),
        }
    }
}

// Retain each remaining pointer/wheel event's raw ordinal for wheel consumption.
// Claimed keys are not restored: KeyHold is a frame-level keymap observation.
fn remaining_events(ctx: &egui::Context) -> Vec<(u32, egui::Event)> {
    ctx.input(|i| {
        let mut delivered = vec![false; i.raw.events.len()];
        let mut end = i.raw.events.len();
        for event in i.events.iter().rev() {
            if let Some(index) = i.raw.events[..end].iter().rposition(|raw| raw == event) {
                delivered[index] = true;
                end = index;
            }
        }
        i.raw
            .events
            .iter()
            .enumerate()
            .filter_map(|(ordinal, event)| {
                delivered[ordinal].then(|| (ordinal as u32, event.clone()))
            })
            .collect()
    })
}

fn emit(
    dispatch: &mut impl FnMut(Sample) -> Result<PressAcceptance, String>,
    emitted: &mut bool,
    button: egui::PointerButton,
    input: I,
    click_count: Option<u32>,
    holds: ViewHolds,
) -> Result<PressAcceptance, String> {
    *emitted = true;
    dispatch(Sample::Pointer {
        button,
        input,
        click_count,
        edge_time: None,
        long_press: false,
        dragged: false,
        line_origin: None,
        holds,
    })
}

/// `dispatch` accepts a press against the current canvas, or consumes a wheel.
/// No future capture exists while an old terminal is being dispatched.
pub(super) fn pointer_inputs(
    ctx: &egui::Context,
    owner: &mut PointerOwner,
    scope: PointerScope,
    enabled: bool,
    keymap: &crate::keymap::Keymap,
    mut dispatch: impl FnMut(Sample) -> Result<PressAcceptance, String>,
) -> Result<(), String> {
    let frame = ctx.cumulative_frame_nr();
    if owner.processed(frame) {
        return Ok(());
    }
    owner.frame = Some(frame);
    let events = remaining_events(ctx);
    // With no position observation in this frame, the context's position is
    // a stable inherited level. Never borrow a later event's final position.
    if owner.position.is_none()
        && !events.iter().any(|(_, e)| {
            matches!(
                e,
                egui::Event::PointerMoved(_) | egui::Event::PointerButton { .. }
            )
        })
    {
        owner.position = ctx.input(|i| i.pointer.interact_pos());
    }
    let mut edges = ctx.input(|i| {
        i.pointer
            .button_edges()
            .collect::<std::collections::VecDeque<_>>()
    });
    let fallback_time = ctx.input(|i| egui::EdgeTime::from(i.time));
    let holds = ViewHolds::read(ctx, keymap);
    let mut modifiers = ctx.input(|i| i.modifiers);
    let mut focused = if events
        .iter()
        .any(|(_, e)| matches!(e, egui::Event::WindowFocused(_)))
    {
        owner.focused
    } else {
        ctx.input(|i| i.focused)
    };
    let mut emitted = false;
    for (button, capture) in BUTTONS.into_iter().zip(&mut owner.captures) {
        if capture.as_ref().is_some_and(|c| c.scope != scope) || !enabled || !focused {
            if capture.take().is_some() {
                emit(&mut dispatch, &mut emitted, button, I::Cancel, None, holds)?;
            }
        }
    }
    // A release belongs to the current capture only. The next press is not
    // inspected until dispatch has applied this sample's document/view changes.
    for (ordinal, event) in events {
        // Canonical edge times already include egui's timestamp validation and
        // frame-time fallback. Consume all buttons in raw order, not just ours.
        let key = match &event {
            egui::Event::PointerButton {
                button, pressed, ..
            } => Some((*button, *pressed)),
            egui::Event::PointerButtonReleased { button, .. } => Some((*button, false)),
            _ => None,
        };
        let edge = key.and_then(|(button, pressed)| {
            if edges
                .front()
                .is_some_and(|e| e.button == button && e.pressed == pressed)
            {
                edges.pop_front()
            } else {
                None
            }
        });
        let click_count = edge.and_then(|e| e.click.map(|(_, count)| count));
        let edge_time = edge.map_or(fallback_time, |e| e.time);
        match event {
            egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers,
            } if BUTTONS.contains(&button) => {
                owner.position = Some(pos);
                let index = BUTTONS.iter().position(|b| *b == button).unwrap();
                if pressed {
                    let acceptance = if enabled && focused {
                        emit(
                            &mut dispatch,
                            &mut emitted,
                            button,
                            I::Press(pos, modifiers),
                            None,
                            holds,
                        )?
                    } else {
                        false.into()
                    };
                    if acceptance.accepted {
                        owner.captures[index] = Some(Capture {
                            pressed_at: edge_time,
                            line_origin: acceptance.line_origin,
                            origin: pos,
                            moved: false,
                            scope,
                            position: pos,
                            modifiers,
                        });
                    }
                } else if let Some(capture) = owner.captures[index].take() {
                    emit(
                        &mut dispatch,
                        &mut emitted,
                        button,
                        I::Move(pos, modifiers),
                        None,
                        holds,
                    )?;
                    emitted = true;
                    let sample = Sample::Pointer {
                        button,
                        input: I::Release(pos, modifiers),
                        edge_time: Some(edge_time),
                        long_press: edge_time.since(capture.pressed_at)
                            > ctx.options(|o| o.input_options.max_click_duration),
                        line_origin: capture.line_origin,
                        click_count,
                        dragged: capture.moved
                            || capture.origin.distance(pos)
                                > ctx.options(|o| o.input_options.max_click_dist),
                        holds,
                    };
                    #[cfg(test)]
                    record_test_release(ctx, &sample);
                    dispatch(sample)?;
                }
            }
            egui::Event::PointerMoved(pos) => {
                owner.position = Some(pos);
                for (button, capture) in BUTTONS.into_iter().zip(&mut owner.captures) {
                    if let Some(c) = capture {
                        c.moved |= c.origin.distance(pos)
                            > ctx.options(|o| o.input_options.max_click_dist);
                        c.position = pos;
                        emit(
                            &mut dispatch,
                            &mut emitted,
                            button,
                            I::Move(pos, c.modifiers),
                            None,
                            holds,
                        )?;
                    }
                }
            }
            egui::Event::ModifiersChanged(changed) => {
                modifiers = changed;
                for (button, capture) in BUTTONS.into_iter().zip(&mut owner.captures) {
                    if let Some(c) = capture {
                        c.modifiers = modifiers;
                        emit(
                            &mut dispatch,
                            &mut emitted,
                            button,
                            I::Move(c.position, c.modifiers),
                            None,
                            holds,
                        )?;
                    }
                }
            }
            egui::Event::PointerButtonReleased { button, .. } if BUTTONS.contains(&button) => {
                let index = BUTTONS.iter().position(|b| *b == button).unwrap();
                if owner.captures[index].take().is_some() {
                    emit(&mut dispatch, &mut emitted, button, I::Cancel, None, holds)?;
                }
            }
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed: true,
                modifiers,
            } if enabled && focused => {
                owner.position = Some(pos);
                emit(
                    &mut dispatch,
                    &mut emitted,
                    egui::PointerButton::Primary,
                    I::Secondary(pos, modifiers),
                    None,
                    holds,
                )?;
            }
            egui::Event::WindowFocused(true) => focused = true,
            egui::Event::WindowFocused(false) | egui::Event::PointerGone => {
                if matches!(event, egui::Event::WindowFocused(false)) {
                    focused = false;
                } else {
                    owner.position = None;
                }
                for (button, capture) in BUTTONS.into_iter().zip(&mut owner.captures) {
                    if capture.take().is_some() {
                        emit(&mut dispatch, &mut emitted, button, I::Cancel, None, holds)?;
                    }
                }
            }
            egui::Event::MouseWheel { .. } if enabled && focused => {
                let options = ctx.options(|o| o.input_options);
                if let Some(input) = crate::wheel_input::project_wheel_event(
                    &event,
                    options,
                    ctx.input(|i| i.viewport_rect().height()),
                ) {
                    if dispatch(Sample::Wheel {
                        brush_notches: crate::ui_helpers::shift_wheel_event_notches(&event),
                        position: owner.position,
                        input,
                        ordinal,
                    })?
                    .accepted
                    {
                        // Reproject a held pointer after this exact view/radius
                        // change. Batching wheel with Press must equal two frames.
                        for (button, capture) in BUTTONS.into_iter().zip(&mut owner.captures) {
                            if let Some(c) = capture {
                                emit(
                                    &mut dispatch,
                                    &mut emitted,
                                    button,
                                    I::Move(c.position, c.modifiers),
                                    None,
                                    holds,
                                )?;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    for (button, capture) in BUTTONS.into_iter().zip(&mut owner.captures) {
        if (!ctx.input(|i| i.pointer.button_down(button)) || !focused) && capture.take().is_some() {
            emit(&mut dispatch, &mut emitted, button, I::Cancel, None, holds)?;
        }
    }
    if !emitted && enabled && focused {
        for (button, capture) in BUTTONS.into_iter().zip(&mut owner.captures) {
            if let Some(c) = capture {
                c.modifiers = modifiers;
                emit(
                    &mut dispatch,
                    &mut emitted,
                    button,
                    I::Move(c.position, c.modifiers),
                    None,
                    holds,
                )?;
            }
        }
        if !emitted {
            emit(
                &mut dispatch,
                &mut emitted,
                egui::PointerButton::Primary,
                I::Hover(owner.position, modifiers),
                None,
                holds,
            )?;
        }
    }
    owner.focused = focused;
    Ok(())
}
