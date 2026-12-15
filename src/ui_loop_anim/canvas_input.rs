//! Sequential transport. Dispatch each sample before considering the next one;
//! only the dispatcher can accept a press against its current canvas transform.
use super::*;
use crate::app::canvas_gesture::CanvasPointerInput as I;
use crate::keymap::{Chord, KeyAction, KeyName};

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
    modifiers: egui::Modifiers,
}
impl Default for PointerOwner {
    fn default() -> Self {
        Self {
            frame: None,
            captures: [None, None],
            focused: true,
            position: None,
            modifiers: egui::Modifiers::NONE,
        }
    }
}
#[derive(Clone)]
struct Capture {
    scope: PointerScope,
    position: egui::Pos2,
    modifiers: egui::Modifiers,
}
impl PointerOwner {
    pub(super) fn processed(&self, frame: u64) -> bool {
        self.frame == Some(frame)
    }
    pub(super) fn cancel(&mut self) {
        self.captures = [None, None];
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
        holds: ViewHolds,
    },
    Wheel {
        position: Option<egui::Pos2>,
        input: crate::wheel_input::WheelInput,
        ordinal: u32,
    },
}

// Observe the existing effective bindings and native key levels. Rewind only
// the unambiguous egui edges, then replay them in input order. Native-only keys
// (including distinct keypad bindings) retain their existing native observation.
struct ViewKeys {
    bindings: [Vec<Chord>; 2],
    down: Vec<(KeyName, bool)>,
    modifiers: egui::Modifiers,
    allowed: bool,
}
impl ViewKeys {
    fn new(ctx: &egui::Context, keymap: &crate::keymap::Keymap, previous: egui::Modifiers) -> Self {
        let permit = crate::keyboard_input::focused_key_state_permit(ctx);
        let allowed =
            permit.is_some() && !crate::keyboard_input::keymap_owner_blocks_shortcuts(ctx);
        #[cfg(windows)]
        let final_modifiers = permit.map_or(egui::Modifiers::NONE, |p| {
            use crate::keymap::{ModKind, modifier_held_via_os};
            egui::Modifiers {
                ctrl: modifier_held_via_os(p, ModKind::Ctrl),
                shift: modifier_held_via_os(p, ModKind::Shift),
                alt: modifier_held_via_os(p, ModKind::Alt),
                ..egui::Modifiers::NONE
            }
        });
        #[cfg(not(windows))]
        let final_modifiers = ctx.input(|i| i.modifiers);
        let bindings = [
            keymap.effective_chords(KeyAction::LaSpacePan),
            keymap.effective_chords(KeyAction::LaScrubZoomHold),
        ];
        let mut down = Vec::new();
        for chord in bindings.iter().flatten() {
            if let Chord::Key { key, .. } = *chord
                && !down.iter().any(|(k, _)| *k == key)
            {
                #[cfg(windows)]
                let held = permit.is_some_and(|p| {
                    keymap.key_held_chord_via_os(
                        p,
                        Chord::new(
                            final_modifiers.ctrl,
                            final_modifiers.shift,
                            final_modifiers.alt,
                            key,
                        ),
                    )
                });
                #[cfg(not(windows))]
                let held = key.to_egui().is_some_and(|k| ctx.input(|i| i.key_down(k)));
                down.push((key, held));
            }
        }
        let events = ctx.input(|i| i.raw.events.clone());
        for event in events.iter().rev() {
            if let egui::Event::Key {
                key,
                pressed,
                repeat: false,
                ..
            } = event
                && let Some(name) = KeyName::from_egui(*key)
                && let Some((_, held)) = down.iter_mut().find(|(k, _)| *k == name)
            {
                *held = !*pressed;
            }
        }
        let modifiers = if events
            .iter()
            .any(|e| matches!(e, egui::Event::ModifiersChanged(_)))
        {
            previous
        } else {
            final_modifiers
        };
        Self {
            bindings,
            down,
            modifiers,
            allowed,
        }
    }
    fn observe(&mut self, event: &egui::Event) {
        match event {
            egui::Event::Key {
                key,
                pressed,
                modifiers,
                ..
            } => {
                self.modifiers = *modifiers;
                if let Some(name) = KeyName::from_egui(*key)
                    && let Some((_, held)) = self.down.iter_mut().find(|(k, _)| *k == name)
                {
                    *held = *pressed;
                }
            }
            egui::Event::ModifiersChanged(m)
            | egui::Event::PointerButton { modifiers: m, .. }
            | egui::Event::PointerButtonReleased { modifiers: m, .. }
            | egui::Event::MouseWheel { modifiers: m, .. } => self.modifiers = *m,
            _ => {}
        }
    }
    fn holds(&self) -> ViewHolds {
        let held = |bindings: &[Chord]| {
            self.allowed
                && bindings.iter().any(|chord| {
                    let Chord::Key {
                        ctrl,
                        shift,
                        alt,
                        key,
                    } = *chord
                    else {
                        return false;
                    };
                    self.modifiers.ctrl == ctrl
                        && self.modifiers.shift == shift
                        && self.modifiers.alt == alt
                        && self.down.iter().any(|(k, down)| *k == key && *down)
                })
        };
        ViewHolds {
            pan: held(&self.bindings[0]),
            scrub: held(&self.bindings[1]),
        }
    }
}

// Restore claimed key observations (e.g. fixed short Space) only for KeyHold
// levels. Mouse/wheel input must still be present in the unconsumed projection.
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
                (delivered[ordinal]
                    || matches!(
                        event,
                        egui::Event::Key { .. } | egui::Event::ModifiersChanged(_)
                    ))
                .then(|| (ordinal as u32, event.clone()))
            })
            .collect()
    })
}

fn emit(
    dispatch: &mut impl FnMut(Sample) -> Result<bool, String>,
    emitted: &mut bool,
    button: egui::PointerButton,
    input: I,
    click_count: Option<u32>,
    holds: ViewHolds,
) -> Result<bool, String> {
    *emitted = true;
    dispatch(Sample::Pointer {
        button,
        input,
        click_count,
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
    mut dispatch: impl FnMut(Sample) -> Result<bool, String>,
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
    let mut clicks = ctx.input(|i| {
        i.pointer
            .released_buttons_with_click_counts()
            .collect::<std::collections::VecDeque<_>>()
    });
    let mut keys = ViewKeys::new(ctx, keymap, owner.modifiers);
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
                emit(
                    &mut dispatch,
                    &mut emitted,
                    button,
                    I::Cancel,
                    None,
                    keys.holds(),
                )?;
            }
        }
    }
    // A release belongs to the current capture only. The next press is not
    // inspected until dispatch has applied this sample's document/view changes.
    for (ordinal, event) in events {
        keys.observe(&event);
        let holds = keys.holds();
        let click_count = match &event {
            egui::Event::PointerButton {
                button,
                pressed: false,
                ..
            }
            | egui::Event::PointerButtonReleased { button, .. } => clicks
                .pop_front()
                .filter(|(b, _)| b == button)
                .and_then(|(_, click)| click.map(|(_, count)| count)),
            _ => None,
        };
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
                    if enabled
                        && focused
                        && emit(
                            &mut dispatch,
                            &mut emitted,
                            button,
                            I::Press(pos, modifiers),
                            None,
                            holds,
                        )?
                    {
                        owner.captures[index] = Some(Capture {
                            scope,
                            position: pos,
                            modifiers,
                        });
                    }
                } else if owner.captures[index].take().is_some() {
                    emit(
                        &mut dispatch,
                        &mut emitted,
                        button,
                        I::Move(pos, modifiers),
                        None,
                        holds,
                    )?;
                    emit(
                        &mut dispatch,
                        &mut emitted,
                        button,
                        I::Release(pos, modifiers),
                        click_count,
                        holds,
                    )?;
                }
            }
            egui::Event::PointerMoved(pos) => {
                owner.position = Some(pos);
                for (button, capture) in BUTTONS.into_iter().zip(&mut owner.captures) {
                    if let Some(c) = capture {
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
            egui::Event::Key { .. } | egui::Event::ModifiersChanged(_) => {
                for (button, capture) in BUTTONS.into_iter().zip(&mut owner.captures) {
                    if let Some(c) = capture {
                        c.modifiers = keys.modifiers;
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
                        position: owner.position,
                        input,
                        ordinal,
                    })? {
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
            emit(
                &mut dispatch,
                &mut emitted,
                button,
                I::Cancel,
                None,
                keys.holds(),
            )?;
        }
    }
    if !emitted && enabled && focused {
        for (button, capture) in BUTTONS.into_iter().zip(&mut owner.captures) {
            if let Some(c) = capture {
                c.modifiers = keys.modifiers;
                emit(
                    &mut dispatch,
                    &mut emitted,
                    button,
                    I::Move(c.position, c.modifiers),
                    None,
                    keys.holds(),
                )?;
            }
        }
        if !emitted {
            emit(
                &mut dispatch,
                &mut emitted,
                egui::PointerButton::Primary,
                I::Hover(owner.position, keys.modifiers),
                None,
                keys.holds(),
            )?;
        }
    }
    owner.focused = focused;
    owner.modifiers = keys.modifiers;
    Ok(())
}
