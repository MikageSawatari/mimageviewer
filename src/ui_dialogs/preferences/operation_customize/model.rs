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
    pub fn allows(self, action: &RingActionId, input: &Input, opened: &[Screen]) -> bool {
        match self {
            Self::Grouped => PRIMARY
                .iter()
                .any(|&s| Self::Screen(s).allows(action, input, opened)),
            Self::EditCommon => route::edit_common_action(action.clone()).is_ok(),
            _ => route::assigned_route(
                &route::canonical(action.clone(), self.screen(), input.kind()),
                self.screen(),
                input.kind(),
                opened,
            )
            .selectable
            .is_ok(),
        }
    }
}
pub fn write_candidate(
    settings: &mut RingShortcutSettings,
    target: CandidateTarget,
    input: &Input,
    value: Option<RingActionId>,
    opened: &[Screen],
) {
    if !target.allows(value.as_ref().unwrap_or(&RingActionId::None), input, opened) {
        return;
    }
    if value == Some(RingActionId::None) && !accepts_none(settings, target, input) {
        return;
    }
    match target {
        CandidateTarget::Screen(s) => write(settings, s, input, value),
        CandidateTarget::EditCommon => {
            if let Input::EditCommon(pattern) = input {
                if let Some(action) = value {
                    write_common(settings, pattern, action);
                }
            }
        }
        _ => {}
    }
}
pub fn gesture_rows_mut(
    settings: &mut RingShortcutSettings,
    screen: Screen,
) -> &mut Vec<MouseGestureBinding> {
    if screen.is_added() {
        &mut settings
            .screens
            .entry(screen.name().into())
            .or_default()
            .gestures
    } else {
        &mut settings
            .mouse_gesture_profile_mut(super::controls::right_drag_context_for_ring_context(
                route::legacy_context(screen),
            ))
            .bindings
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
/// An added screen's explicit "none" hides the shape it would otherwise inherit.
fn inherits_gesture(
    settings: &RingShortcutSettings,
    screen: Screen,
    pattern: &[MouseGestureDirection],
) -> bool {
    let inherited = if !screen.is_added() {
        return false;
    } else if screen.is_edit() {
        &settings.mouse_gestures_edit.bindings
    } else {
        &settings.mouse_gestures_image.bindings
    };
    inherited
        .iter()
        .find(|b| b.pattern == pattern)
        .is_some_and(|b| b.action != RingActionId::None)
}
pub fn remove_gesture_rows(
    state: &mut super::PreferencesState,
    rows: Vec<(Screen, usize, MouseGestureBinding)>,
) {
    if !super::finish_key_edit(state) {
        return;
    }
    let mut proposal = Proposal {
        input: Input::Gesture(
            rows.first()
                .map(|r| r.2.pattern.clone())
                .unwrap_or_default(),
        ),
        changes: vec![],
        unchanged: vec![],
        inherited: vec![],
        grouped: false,
        removals: rows,
        opened: state.assignment_screens.to_vec(),
    };
    for (screen, index, binding) in &proposal.removals {
        let all = gesture_rows(&state.settings.ring_shortcuts, *screen);
        if all.get(*index) != Some(binding) {
            continue;
        }
        if !all[..*index].iter().any(|b| b.pattern == binding.pattern) {
            if let Some(next) = all
                .iter()
                .enumerate()
                .skip(index + 1)
                .find(|(i, b)| {
                    b.pattern == binding.pattern
                        && !proposal
                            .removals
                            .iter()
                            .any(|(s, j, _)| s == screen && j == i)
                })
                .map(|(_, b)| b)
            {
                proposal.changes.push(Change {
                    screen: *screen,
                    before: binding.action.clone(),
                    after: next.action.clone(),
                });
            }
        }
    }
    super::close_edit(state);
    if proposal.changes.is_empty() {
        proposal.apply_to_draft(state);
    } else {
        state.operation_edit.set_proposal(Some(proposal));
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
    EditCommonProfiles,
    EditCommon(Vec<MouseGestureDirection>),
    Gestures,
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
            Self::Gesture(_) | Self::EditCommon(_) | Self::EditCommonProfiles | Self::Gestures => {
                AssignmentInput::Gesture
            }
            _ => AssignmentInput::MouseButton,
        }
    }
    pub fn candidate_target(&self, screen: Option<Screen>) -> CandidateTarget {
        match self {
            Self::EditCommon(_) => CandidateTarget::EditCommon,
            _ => screen
                .map(CandidateTarget::Screen)
                .unwrap_or(CandidateTarget::Grouped),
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
            Self::EditCommon(p) => format!("編集画面で共通: {}", format_mouse_gesture_pattern(p)),
            Self::EditCommonProfiles => "編集画面で共通のジェスチャ".into(),
            Self::Gestures => "ジェスチャを画面ごとに見る".into(),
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
pub fn display_screens(state: &super::PreferencesState) -> Vec<Screen> {
    Screen::all()
        .filter(|s| {
            !s.is_added()
                || state.assignment_screens.contains(s)
                || state.settings.ring_shortcuts.screens.contains_key(s.name())
        })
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
pub fn write(
    settings: &mut RingShortcutSettings,
    screen: Screen,
    input: &Input,
    value: Option<RingActionId>,
) {
    let value = value.map(|a| route::canonical(a, screen, input.kind()));
    if screen.is_added() {
        let hides_inherited =
            matches!(input, Input::Gesture(p) if inherits_gesture(settings, screen, p));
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
                if let Some(action) = value {
                    if let Some(b) = fields.gestures.iter_mut().find(|b| b.pattern == *p) {
                        b.action = action;
                    } else if action != RingActionId::None || hides_inherited {
                        fields.gestures.push(MouseGestureBinding {
                            pattern: p.clone(),
                            action,
                        });
                    }
                } else if let Some(index) = fields.gestures.iter().position(|b| b.pattern == *p) {
                    fields.gestures.remove(index);
                }
            }
            _ => return,
        }
        if fields.is_empty() {
            settings.screens.remove(screen.name());
        }
    } else {
        let context = route::legacy_context(screen);
        if let Input::Gesture(pattern) = input {
            if value == Some(RingActionId::None) || value.is_none() {
                if let Some(row) = gesture_rows_mut(settings, screen)
                    .iter_mut()
                    .find(|b| b.pattern == *pattern)
                {
                    row.action = RingActionId::None;
                }
                return;
            }
        }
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
    NoRegisteredRow,
    Unavailable(route::Unavailable),
}
impl UnchangedReason {
    pub fn full(self) -> String {
        match self {
            Self::Same => "同じ操作です".into(),
            Self::NoRegisteredRow => "この画面には登録した行がありません".into(),
            Self::Unavailable(r) => r.message(),
        }
    }
    pub fn short(self) -> &'static str {
        use route::Unavailable::*;
        match self {
            Self::Same => "同じ操作です",
            Self::NoRegisteredRow => "登録した行がありません",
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
    pub removals: Vec<(Screen, usize, MouseGestureBinding)>,
    pub opened: Vec<Screen>,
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
            removals: vec![],
            opened: opened.to_vec(),
        };
        for &screen in targets {
            let after = route::canonical(action.clone(), screen, p.input.kind());
            if after == RingActionId::None {
                if let Input::Gesture(pattern) = &p.input {
                    if !gesture_rows(settings, screen)
                        .iter()
                        .any(|b| b.pattern == *pattern)
                    {
                        p.unchanged.push((screen, UnchangedReason::NoRegisteredRow));
                        continue;
                    }
                }
            }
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

    pub fn apply_to_draft(self, state: &mut super::PreferencesState) {
        for (screen, index, _) in self.removals.iter().rev() {
            let key = if screen.is_added() {
                screen.name().into()
            } else {
                format!(
                    "legacy:{:?}",
                    super::controls::right_drag_context_for_ring_context(route::legacy_context(
                        *screen
                    ))
                )
            };
            state
                .operation_view
                .cache
                .mutate_rows(&key, super::cache::RowMutation::Remove(*index));
        }
        if self.removals.is_empty() {
            for c in self.changes {
                state.write_operation_candidate(
                    CandidateTarget::Screen(c.screen),
                    &self.input,
                    Some(c.after),
                );
            }
        } else {
            self.apply(&mut state.settings.ring_shortcuts);
        }
    }
    pub fn apply(self, settings: &mut RingShortcutSettings) {
        for (screen, index, binding) in self.removals.iter().rev() {
            let rows = gesture_rows_mut(settings, *screen);
            if rows.get(*index) == Some(binding) {
                rows.remove(*index);
            }
        }
        for c in self.changes {
            if !self.removals.is_empty() {
                continue;
            }
            if !CandidateTarget::Screen(c.screen).allows(&c.after, &self.input, &self.opened) {
                continue;
            }
            write(settings, c.screen, &self.input, Some(c.after));
        }
    }
}
pub fn reset_input(settings: &mut RingShortcutSettings, input: &Input, opened: &[Screen]) {
    if let Input::EditCommon(pattern) = input {
        let defaults = RingShortcutSettings::default();
        let rows = &mut settings.mouse_gestures_edit.bindings;
        rows.retain(|b| b.pattern != *pattern);
        rows.extend(
            defaults
                .mouse_gestures_edit
                .bindings
                .iter()
                .filter(|b| b.pattern == *pattern)
                .cloned(),
        );
        return;
    }
    for screen in Screen::all() {
        reset_screen_input(settings, screen, input, opened);
    }
    // Existing unknown saved screen entries also lose this shape's override.
    if let Input::Gesture(pattern) = input {
        for fields in settings.screens.values_mut() {
            fields.gestures.retain(|b| b.pattern != *pattern);
        }
        settings.screens.retain(|_, f| !f.is_empty());
    }
}

pub fn reset_screen_input(
    settings: &mut RingShortcutSettings,
    screen: Screen,
    input: &Input,
    opened: &[Screen],
) {
    if let Input::EditCommon(_) = input {
        reset_input(settings, input, opened);
        return;
    }
    if screen.is_added() {
        if let Input::Gesture(pattern) = input {
            if let Some(fields) = settings.screens.get_mut(screen.name()) {
                fields.gestures.retain(|b| b.pattern != *pattern);
            }
            settings.screens.retain(|_, f| !f.is_empty());
        } else {
            write(settings, screen, input, None);
        }
    } else {
        let defaults = RingShortcutSettings::default();
        if let Input::Gesture(pattern) = input {
            let context = super::right_drag_context(screen);
            let bindings = &mut settings.mouse_gesture_profile_mut(context).bindings;
            bindings.retain(|b| b.pattern != *pattern);
            bindings.extend(
                defaults
                    .mouse_gesture_profile(context)
                    .bindings
                    .iter()
                    .filter(|b| b.pattern == *pattern)
                    .cloned(),
            );
        } else {
            write(
                settings,
                screen,
                input,
                Some(resolved(&defaults, screen, input, opened).action),
            );
        }
    }
}

pub fn reset_screen(settings: &mut RingShortcutSettings, screen: Screen, kind: AssignmentInput) {
    if screen.is_added() {
        if let Some(fields) = settings.screens.get_mut(screen.name()) {
            match kind {
                AssignmentInput::MouseButton => {
                    for b in [
                        MouseButtonSlot::Back,
                        MouseButtonSlot::Forward,
                        MouseButtonSlot::Middle,
                    ] {
                        *fields.button_mut(b) = None;
                    }
                }
                AssignmentInput::Ring => fields.ring.clear(),
                AssignmentInput::Gesture => fields.gestures.clear(),
            }
        }
        settings.screens.retain(|_, f| !f.is_empty());
    } else {
        let defaults = RingShortcutSettings::default();
        let context = route::legacy_context(screen);
        match kind {
            AssignmentInput::MouseButton => {
                for b in [
                    MouseButtonSlot::Back,
                    MouseButtonSlot::Forward,
                    MouseButtonSlot::Middle,
                ] {
                    let input = Input::Button(b);
                    let value = resolved(&defaults, screen, &input, &[]).action;
                    write(settings, screen, &input, Some(value));
                }
            }
            AssignmentInput::Ring => {
                for &d in RingDirection::all() {
                    write(
                        settings,
                        screen,
                        &Input::Ring(d),
                        Some(defaults.profile(context).slots[d.slot_index()].clone()),
                    );
                }
            }
            AssignmentInput::Gesture => settings.reset_mouse_gesture_profile(
                super::controls::right_drag_context_for_ring_context(context),
            ),
        }
    }
}

/// Removing a legacy gesture deletes the binding; an inheriting screen needs
/// an explicit None so its fallback does not start running instead.
pub fn remove(settings: &mut RingShortcutSettings, screen: Screen, input: &Input) {
    if let Input::Gesture(pattern) = input {
        if screen.is_added() {
            // The inherited chip's cross disables that inherited input in this
            // screen; this is distinct from selecting None for a registered row.
            let rows = gesture_rows_mut(settings, screen);
            if let Some(index) = rows.iter().position(|b| b.pattern == *pattern) {
                rows.remove(index);
            } else {
                rows.push(MouseGestureBinding::new(
                    pattern.clone(),
                    RingActionId::None,
                ));
            }
            return;
        }
        if !screen.is_added() {
            let ctx = match route::legacy_context(screen) {
                RingShortcutContext::Grid => RightDragContext::Grid,
                RingShortcutContext::ImageFullscreen => RightDragContext::ImageFullscreen,
                RingShortcutContext::VideoFullscreen => RightDragContext::VideoFullscreen,
            };
            let rows = &mut settings.mouse_gesture_profile_mut(ctx).bindings;
            if let Some(index) = rows.iter().position(|b| b.pattern == *pattern) {
                rows.remove(index);
            }
            return;
        }
    }
    write(settings, screen, input, Some(RingActionId::None));
}

pub fn reset_key(
    settings: &mut crate::keymap::KeymapSettings,
    chord: crate::keymap::Chord,
) -> Vec<String> {
    let mut errors = Vec::new();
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
        if after.is_empty() && !before.is_empty() {
            errors.push(format!(
                "〈{}〉はキーが無くなります",
                row_owner::key_label(action)
            ));
        }
        if after != before {
            if let Err(error) = write_keys(settings, action, after.clone()) {
                errors.push(error);
                continue;
            }
        }
        if after.len() == default.len() && after.iter().all(|c| default.contains(c)) {
            settings.remove_override(action);
        }
    }
    errors
}

pub fn write_common(
    settings: &mut RingShortcutSettings,
    pattern: &[MouseGestureDirection],
    action: RingActionId,
) {
    let Ok(action) = route::edit_common_action(action) else {
        return;
    };
    let rows = &mut settings.mouse_gestures_edit.bindings;
    if let Some(row) = rows.iter_mut().find(|b| b.pattern == pattern) {
        row.action = action;
    } else if action != RingActionId::None {
        rows.push(MouseGestureBinding::new(pattern.to_vec(), action));
    }
}

impl super::PreferencesState {
    pub(crate) fn write_operation_candidate(
        &mut self,
        target: CandidateTarget,
        input: &Input,
        value: Option<RingActionId>,
    ) {
        if !target.allows(
            value.as_ref().unwrap_or(&RingActionId::None),
            input,
            self.assignment_screens,
        ) || (value == Some(RingActionId::None)
            && !accepts_none(&self.settings.ring_shortcuts, target, input))
        {
            return;
        }
        let profile = match (target, input) {
            (CandidateTarget::EditCommon, Input::EditCommon(p)) => Some((
                "legacy:EditMode".to_owned(),
                self.settings
                    .ring_shortcuts
                    .mouse_gestures_edit
                    .bindings
                    .as_slice(),
                p,
            )),
            (CandidateTarget::Screen(screen), Input::Gesture(p)) => Some((
                if screen.is_added() {
                    screen.name().to_owned()
                } else {
                    format!(
                        "legacy:{:?}",
                        super::controls::right_drag_context_for_ring_context(
                            route::legacy_context(screen)
                        )
                    )
                },
                gesture_rows(&self.settings.ring_shortcuts, screen),
                p,
            )),
            _ => None,
        };
        let identity = profile
            .and_then(|(key, rows, p)| rows.iter().position(|b| b.pattern == *p).map(|i| (key, i)));
        let removing = value.is_none()
            && matches!((target,input),(CandidateTarget::Screen(s),Input::Gesture(_)) if s.is_added());
        write_candidate(
            &mut self.settings.ring_shortcuts,
            target,
            input,
            value,
            self.assignment_screens,
        );
        if let Some((key, index)) = identity {
            if removing {
                self.operation_view
                    .cache
                    .mutate_rows(&key, super::cache::RowMutation::Remove(index));
                return;
            }
            let rows = if target == CandidateTarget::EditCommon {
                self.settings
                    .ring_shortcuts
                    .mouse_gestures_edit
                    .bindings
                    .as_slice()
            } else {
                gesture_rows(&self.settings.ring_shortcuts, target.screen())
            };
            if let Some(binding) = rows.get(index).cloned() {
                self.operation_view
                    .cache
                    .mutate_rows(&key, super::cache::RowMutation::Replace(index, binding));
            }
        }
    }
}
pub fn accepts_none(
    settings: &RingShortcutSettings,
    target: CandidateTarget,
    input: &Input,
) -> bool {
    match input {
        Input::EditCommon(p) => settings
            .mouse_gestures_edit
            .bindings
            .iter()
            .any(|b| b.pattern == *p),
        Input::Gesture(p) => match target {
            CandidateTarget::Grouped => PRIMARY
                .iter()
                .any(|s| gesture_rows(settings, *s).iter().any(|b| b.pattern == *p)),
            CandidateTarget::Screen(s) => {
                gesture_rows(settings, s).iter().any(|b| b.pattern == *p)
                    || inherits_gesture(settings, s, p)
            }
            CandidateTarget::EditCommon => false,
        },
        _ => true,
    }
}
