//! Pure draft changes for §1.1319. No renderer or persistence is called here.
#![allow(dead_code)] // §1.1319 段 4 で外す

use super::model;
use crate::assigned_route::{self as route, AssignmentInput, AssignmentSlot, ResolvedAssignment};
use crate::keymap::{Chord, KeyAction, Keymap, KeymapSettings, OperationScreenId as Screen};
use crate::ring_shortcut::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Destination {
    Screen(Screen),
    EditCommon,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Button(MouseButtonSlot),
    Ring(RingDirection),
    Gesture(Vec<MouseGestureDirection>),
}
impl Input {
    pub fn kind(&self) -> AssignmentInput {
        match self {
            Self::Button(_) => AssignmentInput::MouseButton,
            Self::Ring(_) => AssignmentInput::Ring,
            Self::Gesture(_) => AssignmentInput::Gesture,
        }
    }
    fn slot(&self) -> AssignmentSlot<'_> {
        match self {
            Self::Button(b) => AssignmentSlot::Button(*b),
            Self::Ring(d) => AssignmentSlot::Ring(*d),
            Self::Gesture(p) => AssignmentSlot::Gesture(p),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SavedValue {
    Absent,
    None,
    Action(RingActionId),
}
impl SavedValue {
    fn from_action(action: Option<&RingActionId>) -> Self {
        match action {
            None => Self::Absent,
            Some(RingActionId::None) => Self::None,
            Some(a) => Self::Action(a.clone()),
        }
    }
}
fn context(destination: Destination) -> RightDragContext {
    match destination {
        Destination::EditCommon => RightDragContext::EditMode,
        Destination::Screen(Screen::Grid) => RightDragContext::Grid,
        Destination::Screen(Screen::Video) => RightDragContext::VideoFullscreen,
        Destination::Screen(_) => RightDragContext::ImageFullscreen,
    }
}
fn destinations(_opened: &[Screen]) -> Vec<Destination> {
    Screen::all()
        .map(Destination::Screen)
        .chain(std::iter::once(Destination::EditCommon))
        .collect()
}
fn gesture_rows(
    settings: &RingShortcutSettings,
    destination: Destination,
) -> &[MouseGestureBinding] {
    match destination {
        Destination::Screen(s) if s.is_added() => settings
            .screens
            .get(s.name())
            .map_or(&[], |v| v.gestures.as_slice()),
        _ => {
            &settings
                .mouse_gesture_profile(context(destination))
                .bindings
        }
    }
}
/// Saved identity, not effective/inherited action. Inheritance and explicit None differ.
pub fn saved_value(
    settings: &RingShortcutSettings,
    destination: Destination,
    input: &Input,
) -> SavedValue {
    if let Input::Gesture(pattern) = input {
        return SavedValue::from_action(
            gesture_rows(settings, destination)
                .iter()
                .find(|r| r.pattern == *pattern)
                .map(|r| &r.action),
        );
    }
    let Destination::Screen(screen) = destination else {
        return SavedValue::Absent;
    };
    if screen.is_added() {
        let Some(fields) = settings.screens.get(screen.name()) else {
            return SavedValue::Absent;
        };
        return SavedValue::from_action(match input {
            Input::Button(MouseButtonSlot::Back) => fields.back.as_ref(),
            Input::Button(MouseButtonSlot::Forward) => fields.forward.as_ref(),
            Input::Button(MouseButtonSlot::Middle) => fields.middle.as_ref(),
            Input::Ring(d) => fields.ring.get(route::direction_name(*d)),
            Input::Gesture(_) => unreachable!(),
        });
    }
    let c = route::legacy_context(screen);
    let action = match input {
        Input::Button(b) => settings.mouse_button_profile(c).action(*b),
        Input::Ring(d) => settings.profile(c).slots[d.slot_index()].clone(),
        Input::Gesture(_) => unreachable!(),
    };
    SavedValue::from_action(Some(&action))
}
/// Canonical aliases compare equal within a saved destination, without rewriting it.
pub fn saved_values_equal(
    a: &SavedValue,
    b: &SavedValue,
    destination: Destination,
    input: &Input,
) -> bool {
    match (a, b) {
        (SavedValue::Action(a), SavedValue::Action(b)) => match destination {
            Destination::Screen(s) => {
                route::canonical(a.clone(), s, input.kind())
                    == route::canonical(b.clone(), s, input.kind())
            }
            Destination::EditCommon => {
                route::edit_common_action(a.clone())
                    .ok()
                    .zip(route::edit_common_action(b.clone()).ok())
                    .is_some_and(|(a, b)| a == b)
                    || a == b
            }
        },
        _ => a == b,
    }
}
#[derive(Clone, Debug)]
pub enum Choice {
    Action(RingActionId),
    None,
    Inherit,
}
#[derive(Clone, Debug)]
pub struct Assignment {
    pub destination: Destination,
    pub input: Input,
    pub choice: Choice,
}
#[derive(Clone, Debug)]
pub enum Request {
    Assign(Vec<Assignment>),
    Redraw {
        from: Vec<MouseGestureDirection>,
        to: Vec<MouseGestureDirection>,
    },
    DeleteGesture(Vec<MouseGestureDirection>),
    ResetInput(Input),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeError {
    InvalidPattern,
    InvalidDestination,
    Unavailable(route::Unavailable),
    Occupied(Vec<Destination>),
}
#[derive(Clone, Debug)]
pub struct SavedChange {
    pub destination: Destination,
    pub input: Input,
    pub before: SavedValue,
    pub after: SavedValue,
}
#[derive(Clone, Debug)]
pub struct ScreenChange {
    pub screen: Screen,
    pub input: Input,
    pub before: ResolvedAssignment,
    pub after: ResolvedAssignment,
    /// True when no saved field in this screen changed, but its inherited result did.
    pub inherited: bool,
}
#[derive(Clone, Debug)]
pub struct ComputedChange {
    pub settings: RingShortcutSettings,
    pub saved: Vec<SavedChange>,
    pub screens: Vec<ScreenChange>,
}
/// The only gesture writer on the new side. Replace in place, remove all later
/// copies defensively, and never create None in a non-inheriting profile.
fn replace_gesture(
    settings: &mut RingShortcutSettings,
    destination: Destination,
    pattern: &[MouseGestureDirection],
    row: Option<MouseGestureBinding>,
) {
    let added = matches!(destination, Destination::Screen(s) if s.is_added());
    let row = row.filter(|b| added || b.action != RingActionId::None);
    let rows = match destination {
        Destination::Screen(s) if s.is_added() => {
            &mut settings
                .screens
                .entry(s.name().into())
                .or_default()
                .gestures
        }
        _ => {
            &mut settings
                .mouse_gesture_profile_mut(context(destination))
                .bindings
        }
    };
    let mut replacement = row;
    let mut found = false;
    rows.retain_mut(|row| {
        if row.pattern != pattern {
            return true;
        }
        if found {
            return false;
        }
        found = true;
        if let Some(value) = replacement.take() {
            *row = value;
            true
        } else {
            false
        }
    });
    if let Some(value) = replacement {
        rows.push(value);
    }
    settings.screens.retain(|_, f| !f.is_empty());
}
fn put(
    settings: &mut RingShortcutSettings,
    destination: Destination,
    input: &Input,
    value: SavedValue,
) {
    let action = match value {
        SavedValue::Absent => None,
        SavedValue::None => Some(RingActionId::None),
        SavedValue::Action(a) => Some(a),
    };
    if let Input::Gesture(p) = input {
        replace_gesture(
            settings,
            destination,
            p,
            action.map(|a| MouseGestureBinding::new(p.clone(), a)),
        );
        return;
    }
    let Destination::Screen(s) = destination else {
        return;
    };
    if s.is_added() {
        let fields = settings.screens.entry(s.name().into()).or_default();
        match input {
            Input::Button(b) => *fields.button_mut(*b) = action,
            Input::Ring(d) => {
                if let Some(a) = action {
                    fields.ring.insert(route::direction_name(*d).into(), a);
                } else {
                    fields.ring.remove(route::direction_name(*d));
                }
            }
            Input::Gesture(_) => unreachable!(),
        }
        settings.screens.retain(|_, f| !f.is_empty());
    } else {
        let action = action.unwrap_or_default();
        let c = route::legacy_context(s);
        match input {
            Input::Button(b) => {
                let fields = settings.mouse_button_profile_mut(c);
                *match b {
                    MouseButtonSlot::Back => &mut fields.back,
                    MouseButtonSlot::Forward => &mut fields.forward,
                    MouseButtonSlot::Middle => &mut fields.middle,
                } = action;
            }
            Input::Ring(d) => settings.profile_mut(c).slots[d.slot_index()] = action,
            Input::Gesture(_) => unreachable!(),
        }
    }
}
/// Inheritance is determined by resolve itself, after removing the local value.
pub fn inherited(
    settings: &RingShortcutSettings,
    screen: Screen,
    input: &Input,
    opened: &[Screen],
) -> ResolvedAssignment {
    let mut copy = settings.clone();
    put(
        &mut copy,
        Destination::Screen(screen),
        input,
        SavedValue::Absent,
    );
    route::resolve(&copy, screen, input.slot(), opened)
}
fn normalize_input(input: &Input) -> Result<Input, ChangeError> {
    Ok(match input {
        Input::Gesture(p) => Input::Gesture(
            normalize_mouse_gesture_pattern(p.clone()).ok_or(ChangeError::InvalidPattern)?,
        ),
        _ => input.clone(),
    })
}
fn assign(
    settings: &mut RingShortcutSettings,
    assignment: &Assignment,
    opened: &[Screen],
) -> Result<(), ChangeError> {
    let destination = assignment.destination;
    let input = normalize_input(&assignment.input)?;
    if destination == Destination::EditCommon && !matches!(input, Input::Gesture(_)) {
        return Err(ChangeError::InvalidDestination);
    }
    if let Destination::Screen(s) = destination {
        if s.is_added() && !opened.contains(&s) {
            return Err(ChangeError::InvalidDestination);
        }
        if s.is_edit() && matches!(input, Input::Ring(_)) {
            return Err(ChangeError::Unavailable(route::Unavailable::EditRing));
        }
    }
    let value = match &assignment.choice {
        Choice::Action(action) => {
            let action = match destination {
                Destination::Screen(s) => {
                    let a = route::canonical(action.clone(), s, input.kind());
                    route::assigned_route(&a, s, input.kind(), opened)
                        .selectable
                        .map_err(ChangeError::Unavailable)?;
                    a
                }
                Destination::EditCommon => {
                    route::edit_common_action(action.clone()).map_err(ChangeError::Unavailable)?
                }
            };
            if action == RingActionId::None {
                return assign(
                    settings,
                    &Assignment {
                        destination,
                        input,
                        choice: Choice::None,
                    },
                    opened,
                );
            }
            SavedValue::Action(action)
        }
        Choice::Inherit => {
            if !matches!(destination, Destination::Screen(s) if s.is_added()) {
                return Err(ChangeError::InvalidDestination);
            }
            SavedValue::Absent
        }
        Choice::None => match destination {
            Destination::Screen(s) if s.is_added() => {
                if inherited(settings, s, &input, opened).action == RingActionId::None {
                    SavedValue::Absent
                } else {
                    SavedValue::None
                }
            }
            _ if matches!(input, Input::Gesture(_)) => SavedValue::Absent,
            _ => SavedValue::None,
        },
    };
    if !saved_values_equal(
        &saved_value(settings, destination, &input),
        &value,
        destination,
        &input,
    ) {
        put(settings, destination, &input, value);
    }
    Ok(())
}
/// Compute once against a copy. Failure never modifies the caller's draft.
pub fn calculate(
    settings: &RingShortcutSettings,
    request: &Request,
    opened: &[Screen],
) -> Result<ComputedChange, ChangeError> {
    let mut after = settings.clone();
    let mut inputs = Vec::new();
    match request {
        Request::Assign(assignments) => {
            for a in assignments {
                assign(&mut after, a, opened)?;
                let input = normalize_input(&a.input)?;
                if !inputs.contains(&input) {
                    inputs.push(input);
                }
            }
        }
        Request::Redraw { from, to } => {
            let from =
                normalize_mouse_gesture_pattern(from.clone()).ok_or(ChangeError::InvalidPattern)?;
            let to =
                normalize_mouse_gesture_pattern(to.clone()).ok_or(ChangeError::InvalidPattern)?;
            let occupied: Vec<_> = destinations(opened)
                .into_iter()
                .filter(|&d| gesture_rows(settings, d).iter().any(|b| b.pattern == to))
                .collect();
            if !occupied.is_empty() {
                return Err(ChangeError::Occupied(occupied));
            }
            for destination in destinations(opened) {
                if let Some(row) = gesture_rows(settings, destination)
                    .iter()
                    .find(|b| b.pattern == from)
                {
                    let action = row.action.clone();
                    replace_gesture(
                        &mut after,
                        destination,
                        &from,
                        Some(MouseGestureBinding::new(to.clone(), action)),
                    );
                }
            }
            inputs.extend([Input::Gesture(from), Input::Gesture(to)]);
        }
        Request::DeleteGesture(pattern) => {
            let pattern = normalize_mouse_gesture_pattern(pattern.clone())
                .ok_or(ChangeError::InvalidPattern)?;
            for destination in destinations(opened) {
                replace_gesture(&mut after, destination, &pattern, None);
            }
            inputs.push(Input::Gesture(pattern));
        }
        Request::ResetInput(input) => {
            let input = normalize_input(input)?;
            let defaults = RingShortcutSettings::default();
            for destination in destinations(opened) {
                if destination == Destination::EditCommon && !matches!(input, Input::Gesture(_)) {
                    continue;
                }
                let value = match destination {
                    Destination::Screen(s) if s.is_added() => SavedValue::Absent,
                    _ => saved_value(&defaults, destination, &input),
                };
                put(&mut after, destination, &input, value);
            }
            inputs.push(input);
        }
    }
    let mut saved = Vec::new();
    let mut screens = Vec::new();
    for input in inputs {
        for destination in destinations(opened) {
            let before = saved_value(settings, destination, &input);
            let value = saved_value(&after, destination, &input);
            if !saved_values_equal(&before, &value, destination, &input) {
                saved.push(SavedChange {
                    destination,
                    input: input.clone(),
                    before,
                    after: value,
                });
            }
        }
        for screen in model::screens(opened) {
            let before = route::resolve(settings, screen, input.slot(), opened);
            let value = route::resolve(&after, screen, input.slot(), opened);
            if before != value {
                let inherited = saved_values_equal(
                    &saved_value(settings, Destination::Screen(screen), &input),
                    &saved_value(&after, Destination::Screen(screen), &input),
                    Destination::Screen(screen),
                    &input,
                );
                screens.push(ScreenChange {
                    screen,
                    input: input.clone(),
                    before,
                    after: value,
                    inherited,
                });
            }
        }
    }
    Ok(ComputedChange {
        settings: after,
        saved,
        screens,
    })
}
/// All saved shapes plus context defaults, independent of actions and inheritance.
pub fn gesture_patterns(
    settings: &RingShortcutSettings,
    opened: &[Screen],
) -> Vec<Vec<MouseGestureDirection>> {
    let mut patterns = Vec::new();
    for destination in destinations(opened) {
        patterns.extend(
            gesture_rows(settings, destination)
                .iter()
                .map(|b| b.pattern.clone()),
        );
    }
    for &context in RightDragContext::all() {
        patterns.extend(
            default_gesture_profile_for_context(context)
                .bindings
                .into_iter()
                .map(|b| b.pattern),
        );
    }
    patterns.sort_by(|a, b| compare_mouse_gesture_patterns(a, b));
    patterns.dedup();
    patterns
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyError {
    Invalid(String),
    Full,
    Peer { action: KeyAction, reason: String },
}
#[derive(Clone, Debug)]
pub struct KeyAddition {
    pub chord: Chord,
    /// Exact, removable overlapping owners; partial trigger collisions are excluded.
    pub peers: Vec<KeyAction>,
    pub blocked_peer: Option<KeyError>,
}
/// The exact-owner list and the write both use the existing conflict engine.
pub fn key_addition(
    settings: &KeymapSettings,
    action: KeyAction,
    text: &str,
) -> Result<KeyAddition, KeyError> {
    let chord = crate::keymap::parse_chord_for_action(action, text)
        .map_err(|e| KeyError::Invalid(e.to_string()))?
        .ok_or_else(|| KeyError::Invalid("キーを選んでください".into()))?;
    let keymap = Keymap::for_assignment_preview(settings);
    let mut own = keymap.effective_chords(action);
    if !own.contains(&chord) {
        if own.len() >= 3 {
            return Err(KeyError::Full);
        }
        own.push(chord);
    }
    let mut preview = settings.clone();
    model::write_keys(&mut preview, action, own).map_err(KeyError::Invalid)?;
    let preview = Keymap::for_assignment_preview(&preview);
    let mut peers = Vec::new();
    let mut blocked_peer = None;
    for conflict in preview
        .binding_conflicts()
        .into_iter()
        .filter(|c| c.chord == chord)
    {
        let peer = if conflict.action == action {
            conflict.other_action
        } else if conflict.other_action == Some(action) {
            Some(conflict.action)
        } else {
            None
        };
        if let Some(peer) = peer {
            if peer != action
                && peer.is_user_facing()
                && preview.effective_chords(peer).contains(&chord)
                && !peers.contains(&peer)
            {
                match remove_key(settings, peer, chord) {
                    Ok(_) => peers.push(peer),
                    Err(KeyError::Invalid(reason)) => {
                        blocked_peer = Some(KeyError::Peer {
                            action: peer,
                            reason,
                        })
                    }
                    Err(error) => blocked_peer = Some(error),
                }
            }
        }
    }
    Ok(KeyAddition {
        chord,
        peers,
        blocked_peer,
    })
}
/// Atomically add a key and, optionally, remove its exact overlapping owners.
pub fn add_key(
    settings: &KeymapSettings,
    action: KeyAction,
    text: &str,
    remove_peers: bool,
) -> Result<KeymapSettings, KeyError> {
    let addition = key_addition(settings, action, text)?;
    let keymap = Keymap::for_assignment_preview(settings);
    let mut result = settings.clone();
    if remove_peers {
        if let Some(error) = addition.blocked_peer {
            return Err(error);
        }
        for &peer in &addition.peers {
            let mut keys = keymap.effective_chords(peer);
            keys.retain(|c| *c != addition.chord);
            model::write_keys(&mut result, peer, keys).map_err(|reason| KeyError::Peer {
                action: peer,
                reason,
            })?;
        }
    }
    let mut keys = keymap.effective_chords(action);
    if !keys.contains(&addition.chord) {
        keys.push(addition.chord);
        model::write_keys(&mut result, action, keys).map_err(KeyError::Invalid)?;
    }
    Ok(result)
}
/// Cross/remove share the same writer and validation as adding a key.
pub fn remove_key(
    settings: &KeymapSettings,
    action: KeyAction,
    chord: Chord,
) -> Result<KeymapSettings, KeyError> {
    let keymap = Keymap::for_assignment_preview(settings);
    let mut keys = keymap.effective_chords(action);
    if !keys.contains(&chord) {
        return Ok(settings.clone());
    }
    keys.retain(|c| *c != chord);
    let mut result = settings.clone();
    model::write_keys(&mut result, action, keys).map_err(KeyError::Invalid)?;
    Ok(result)
}

/// Restore one action, validating the full default replacement before changing a copy.
pub fn reset_action_keys(
    settings: &KeymapSettings,
    action: KeyAction,
) -> Result<KeymapSettings, KeyError> {
    let mut result = settings.clone();
    model::write_keys(
        &mut result,
        action,
        action.default_chords().iter().collect(),
    )
    .map_err(KeyError::Invalid)?;
    result.remove_override(action);
    Ok(result)
}

#[cfg(test)]
mod tests;
