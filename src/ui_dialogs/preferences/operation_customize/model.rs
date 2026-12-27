//! Draft-only assignment operations. UI and tests share these transitions.
use super::row_owner;
use crate::assigned_route::{self as route, AssignmentInput, AssignmentSlot, AssignmentSource};
use crate::keymap::OperationScreenId as Screen;
use crate::ring_shortcut::*;

pub const PRIMARY: &[Screen] = &[Screen::Grid, Screen::Image, Screen::Video];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandidateTarget {
    Grouped,
    Screen(Screen),
    EditCommon,
}
impl From<Screen> for CandidateTarget {
    fn from(s: Screen) -> Self {
        Self::Screen(s)
    }
}
impl CandidateTarget {
    pub fn screen(self) -> Screen {
        match self {
            Self::Screen(s) => s,
            _ => Screen::Image,
        }
    }
}

pub fn gesture_rows(settings: &RingShortcutSettings, screen: Screen) -> &[MouseGestureBinding] {
    if screen.is_added() {
        settings
            .screens
            .get(screen.name())
            .map(|f| f.gestures.as_slice())
            .unwrap_or_default()
    } else {
        &settings
            .mouse_gesture_profile(super::controls::right_drag_context_for_ring_context(
                route::legacy_context(screen),
            ))
            .bindings
    }
}

/// All keyboard writes, including restores, validate the complete replacement.
pub fn write_keys(
    settings: &mut crate::keymap::KeymapSettings,
    action: crate::keymap::KeyAction,
    chords: Vec<crate::keymap::Chord>,
) -> Result<(), String> {
    if chords.len() > 3 {
        return Err(format!(
            "{}はキーが 3 個あるので戻せません。1 つ外してください",
            row_owner::key_label(action)
        ));
    }
    let mut unique = Vec::new();
    for chord in chords {
        crate::keymap::parse_chord_for_action(action, &chord.display_name())
            .map_err(|e| e.to_string())?;
        if unique.contains(&chord) {
            return Err("同じキーは複数登録できません".into());
        }
        unique.push(chord);
    }
    settings.set_override_chords(action, unique);
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Button(MouseButtonSlot),
    Ring(RingDirection),
    Gesture(Vec<MouseGestureDirection>),
    Keyboard,
    Fixed,
}
impl Default for Input {
    fn default() -> Self {
        Self::Button(MouseButtonSlot::Back)
    }
}
impl Input {
    pub fn kind(&self) -> AssignmentInput {
        match self {
            Self::Ring(_) => AssignmentInput::Ring,
            Self::Gesture(_) => AssignmentInput::Gesture,
            _ => AssignmentInput::MouseButton,
        }
    }
    pub fn slot(&self) -> AssignmentSlot<'_> {
        match self {
            Self::Button(b) => AssignmentSlot::Button(*b),
            Self::Ring(d) => AssignmentSlot::Ring(*d),
            Self::Gesture(p) => AssignmentSlot::Gesture(p),
            _ => unreachable!("non-assignable input"),
        }
    }
    pub fn label(&self) -> String {
        match self {
            Self::Button(b) => b.label().into(),
            Self::Ring(d) => format!("リング {}", d.label()),
            Self::Gesture(p) => format_mouse_gesture_pattern(p),
            Self::Keyboard => "キーボード".into(),
            Self::Fixed => "ゲームパッドの固定ボタン".into(),
        }
    }
}
pub fn screens(opened: &[Screen]) -> Vec<Screen> {
    Screen::all()
        .filter(|s| !s.is_added() || opened.contains(s))
        .collect()
}

pub fn resolved(
    settings: &RingShortcutSettings,
    screen: Screen,
    input: &Input,
    opened: &[Screen],
) -> route::ResolvedAssignment {
    route::resolve(settings, screen, input.slot(), opened)
}
pub fn description(
    settings: &RingShortcutSettings,
    screen: Screen,
    input: &Input,
    opened: &[Screen],
) -> String {
    let r = resolved(settings, screen, input, opened);
    if screen.is_edit() && matches!(input, Input::Ring(_)) {
        return route::Unavailable::EditRing.message();
    }
    let name = super::row_owner::label(&r.action, screen);
    if let Some(reason) = r.unavailable_message(screen, input.kind(), opened) {
        let source = match r.source {
            AssignmentSource::Image => "画像と同じ設定",
            AssignmentSource::EditCommon => "編集画面で共通の設定",
            _ => "設定",
        };
        return format!("{reason} ({source}: {name})");
    }
    match r.source {
        AssignmentSource::Image => format!("画像と同じ ({name})"),
        AssignmentSource::EditCommon => format!("編集画面で共通 ({name})"),
        AssignmentSource::NoAction => "何も起きない".into(),
        AssignmentSource::Screen if r.action == RingActionId::None => {
            "この画面では使わない (なし)".into()
        }
        AssignmentSource::Screen => format!("この画面の設定: {name}"),
        AssignmentSource::Legacy => name.into(),
    }
}
pub fn equivalent(
    a: &RingActionId,
    sa: Screen,
    b: &RingActionId,
    sb: Screen,
    kind: AssignmentInput,
) -> bool {
    let a = route::canonical(a.clone(), sa, kind);
    let b = route::canonical(b.clone(), sb, kind);
    a == b
        || super::row_owner::key(&a, sa)
            .zip(super::row_owner::key(&b, sb))
            .is_some_and(|(a, b)| a == b)
}
pub fn common(
    settings: &RingShortcutSettings,
    input: &Input,
    opened: &[Screen],
) -> Option<RingActionId> {
    let first = resolved(settings, Screen::Grid, input, opened).action;
    PRIMARY
        .iter()
        .copied()
        .all(|s| {
            equivalent(
                &first,
                Screen::Grid,
                &resolved(settings, s, input, opened).action,
                s,
                input.kind(),
            )
        })
        .then_some(first)
}
