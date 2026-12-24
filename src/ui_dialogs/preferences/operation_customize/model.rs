//! Draft-only assignment operations. UI and tests share these transitions.
use crate::assigned_route::{self as route, AssignmentInput, AssignmentSlot, AssignmentSource};
use crate::keymap::OperationScreenId as Screen;
use crate::ring_shortcut::*;

pub const PRIMARY: &[Screen] = &[Screen::Grid, Screen::Image, Screen::Video];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Button(MouseButtonSlot),
    Ring(RingDirection),
    Gesture(Vec<MouseGestureDirection>),
    EditCommon,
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
            Self::Gesture(_) | Self::EditCommon => AssignmentInput::Gesture,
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
    pub fn title(&self) -> String {
        match self {
            Self::Gesture(_) => format!("ジェスチャ {}", self.label()),
            _ => self.label(),
        }
    }
    pub fn label(&self) -> String {
        match self {
            Self::Button(b) => b.label().into(),
            Self::Ring(d) => format!("リング {}", d.label()),
            Self::Gesture(p) => format_mouse_gesture_pattern(p),
            Self::EditCommon => "編集画面で共通のジェスチャ".into(),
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
    let name = r.action.label_for_context(route::legacy_context(screen));
    let text = match r.source {
        AssignmentSource::Image => format!("画像と同じ ({name})"),
        AssignmentSource::EditCommon => format!("編集画面で共通 ({name})"),
        AssignmentSource::NoAction => "何も起きない".into(),
        AssignmentSource::Screen if r.action == RingActionId::None => {
            "この画面では使わない (なし)".into()
        }
        AssignmentSource::Screen => format!("この画面の設定: {name}"),
        AssignmentSource::Legacy => name.into(),
    };
    match r.unavailable_message(screen, input.kind(), opened) {
        Some(reason) => format!("{text} / {reason}"),
        None => text,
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
        || route::row_key(&a, sa)
            .zip(route::row_key(&b, sb))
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
pub fn write(
    settings: &mut RingShortcutSettings,
    screen: Screen,
    input: &Input,
    value: Option<RingActionId>,
) {
    let value = value.map(|a| route::canonical(a, screen, input.kind()));
    if screen.is_added() {
        let fields = settings.screens.entry(screen.name().into()).or_default();
        match input {
            Input::Button(b) => *fields.button_mut(*b) = value,
            Input::Ring(d) => {
                let key = route::direction_name(*d);
                if let Some(value) = value {
                    fields.ring.insert(key.into(), value);
                } else {
                    fields.ring.remove(key);
                }
            }
            Input::Gesture(p) => {
                fields.gestures.retain(|b| b.pattern != *p);
                if let Some(action) = value {
                    fields.gestures.push(MouseGestureBinding {
                        pattern: p.clone(),
                        action,
                    });
                }
            }
            _ => return,
        }
        if fields.is_empty() {
            settings.screens.remove(screen.name());
        }
    } else {
        let context = route::legacy_context(screen);
        let value = value.unwrap_or_default();
        match input {
            Input::Button(b) => {
                let p = settings.mouse_button_profile_mut(context);
                match b {
                    MouseButtonSlot::Back => p.back = value,
                    MouseButtonSlot::Forward => p.forward = value,
                    MouseButtonSlot::Middle => p.middle = value,
                }
            }
            Input::Ring(d) => settings.profile_mut(context).slots[d.slot_index()] = value,
            Input::Gesture(pattern) => {
                let ctx = match context {
                    RingShortcutContext::Grid => RightDragContext::Grid,
                    RingShortcutContext::ImageFullscreen => RightDragContext::ImageFullscreen,
                    RingShortcutContext::VideoFullscreen => RightDragContext::VideoFullscreen,
                };
                let p = settings.mouse_gesture_profile_mut(ctx);
                if let Some(b) = p.bindings.iter_mut().find(|b| b.pattern == *pattern) {
                    b.action = value;
                } else {
                    p.bindings.push(MouseGestureBinding {
                        pattern: pattern.clone(),
                        action: value,
                    });
                }
            }
            _ => {}
        }
    }
}
#[derive(Clone, Debug)]
pub struct Change {
    pub screen: Screen,
    pub before: RingActionId,
    pub after: RingActionId,
}
#[derive(Clone, Copy, Debug)]
pub enum UnchangedReason {
    Same,
    Unavailable(route::Unavailable),
}
impl UnchangedReason {
    pub fn full(self) -> String {
        match self {
            Self::Same => "同じ操作です".into(),
            Self::Unavailable(r) => r.message(),
        }
    }
    pub fn short(self) -> &'static str {
        use route::Unavailable::*;
        match self {
            Self::Same => "同じ操作です",
            Self::Unavailable(Hold | KeyOnly | Unconnected) => "キーだけで使えます",
            Self::Unavailable(WrongScreen(_)) => "この画面では使えません",
            Self::Unavailable(EditingSafety | Editing | NotForEditing) => "編集中は使えません",
            Self::Unavailable(PageOverview) => "ページ一覧では使えません",
            Self::Unavailable(Unknown) => "不明な操作です",
            Self::Unavailable(EditRing) => "リングは使えません",
            Self::Unavailable(EditCommon) => "画面ごとの欄で設定します",
        }
    }
}
#[derive(Clone, Debug)]
pub struct Proposal {
    pub input: Input,
    pub changes: Vec<Change>,
    pub unchanged: Vec<(Screen, UnchangedReason)>,
    pub inherited: Vec<Screen>,
    pub grouped: bool,
}
impl Proposal {
    pub fn new(
        settings: &RingShortcutSettings,
        input: Input,
        action: RingActionId,
        targets: &[Screen],
        opened: &[Screen],
        grouped: bool,
    ) -> Self {
        let mut p = Self {
            input,
            changes: vec![],
            unchanged: vec![],
            inherited: vec![],
            grouped,
        };
        for &screen in targets {
            let after = route::canonical(action.clone(), screen, p.input.kind());
            let admission = route::assigned_route(&after, screen, p.input.kind(), opened);
            if let Err(reason) = admission.selectable {
                p.unchanged
                    .push((screen, UnchangedReason::Unavailable(reason)));
                continue;
            }
            let before = resolved(settings, screen, &p.input, opened).action;
            if before != after {
                p.changes.push(Change {
                    screen,
                    before,
                    after,
                });
            } else {
                p.unchanged.push((screen, UnchangedReason::Same));
            }
        }
        if p.changes.iter().any(|c| c.screen == Screen::Image) {
            p.inherited = screens(opened)
                .into_iter()
                .filter(|s| {
                    s.is_added()
                        && resolved(settings, *s, &p.input, opened).source
                            == AssignmentSource::Image
                })
                .collect();
        }
        p
    }
    pub fn needs_confirmation(&self) -> bool {
        self.grouped || self.changes.iter().any(|c| c.before != RingActionId::None)
    }
    pub fn apply(self, settings: &mut RingShortcutSettings) {
        for c in self.changes {
            write(settings, c.screen, &self.input, Some(c.after));
        }
    }
}
pub fn reset_input(settings: &mut RingShortcutSettings, input: &Input, opened: &[Screen]) {
    let defaults = RingShortcutSettings::default();
    if let Input::Gesture(pattern) = input {
        for &context in RightDragContext::all() {
            let original = defaults.mouse_gesture_profile(context);
            let bindings = &mut settings.mouse_gesture_profile_mut(context).bindings;
            bindings.retain(|b| b.pattern != *pattern);
            bindings.extend(
                original
                    .bindings
                    .iter()
                    .filter(|b| b.pattern == *pattern)
                    .cloned(),
            );
        }
        for fields in settings.screens.values_mut() {
            fields.gestures.retain(|b| b.pattern != *pattern);
        }
        settings.screens.retain(|_, f| !f.is_empty());
        return;
    }
    for s in Screen::all() {
        if s.is_added() {
            write(settings, s, input, None);
        } else {
            let action = resolved(&defaults, s, input, opened).action;
            write(settings, s, input, Some(action));
        }
    }
}

/// Removing a legacy gesture deletes the binding; an inheriting screen needs
/// an explicit None so its fallback does not start running instead.
pub fn remove(settings: &mut RingShortcutSettings, screen: Screen, input: &Input) {
    if let Input::Gesture(pattern) = input {
        if !screen.is_added() {
            let ctx = match route::legacy_context(screen) {
                RingShortcutContext::Grid => RightDragContext::Grid,
                RingShortcutContext::ImageFullscreen => RightDragContext::ImageFullscreen,
                RingShortcutContext::VideoFullscreen => RightDragContext::VideoFullscreen,
            };
            settings
                .mouse_gesture_profile_mut(ctx)
                .bindings
                .retain(|b| b.pattern != *pattern);
            return;
        }
    }
    write(settings, screen, input, Some(RingActionId::None));
}

pub fn reset_key(settings: &mut crate::keymap::KeymapSettings, chord: crate::keymap::Chord) {
    let current = crate::keymap::Keymap::from_settings(settings);
    let defaults = crate::keymap::Keymap::from_settings(&Default::default());
    for &action in crate::keymap::KeyAction::all() {
        let before = current.effective_chords(action);
        let default = defaults.effective_chords(action);
        if !before.contains(&chord) && !default.contains(&chord) {
            continue;
        }
        let mut after: Vec<_> = before.iter().copied().filter(|c| *c != chord).collect();
        if default.contains(&chord) {
            after.push(chord);
        }
        if after.len() == default.len() && after.iter().all(|c| default.contains(c)) {
            settings.remove_override(action);
        } else if after != before {
            settings.set_override_chords(action, after);
        }
    }
}
