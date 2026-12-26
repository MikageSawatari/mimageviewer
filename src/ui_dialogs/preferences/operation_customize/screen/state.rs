use super::*;
#[derive(Default)]
pub(crate) struct Filters {
    pub name: String,
    pub key: String,
    pub screen: Option<Screen>,
    pub category: String,
    pub assignment: AssignmentFilter,
}
impl Filters {
    pub(super) fn is_empty(&self) -> bool {
        self.name.is_empty()
            && self.key.is_empty()
            && self.screen.is_none()
            && self.category.is_empty()
            && self.assignment == AssignmentFilter::All
    }
}
pub(crate) struct State {
    pub selected: Option<Target>,
    pub filters: Filters,
    pub small: SmallWindow,
    pub reveal: Option<Target>,
    pub(crate) cache: Option<Cache>,
    pub(crate) initial: OperationCustomizeBundle,
}
impl State {
    pub fn new(settings: &Settings) -> Self {
        Self {
            selected: None,
            filters: Filters::default(),
            small: SmallWindow::None,
            reveal: None,
            cache: None,
            initial: OperationCustomizeBundle::from_settings(settings),
        }
    }
    pub(crate) fn changed(&mut self) {
        self.cache = None;
    }
    pub(crate) fn dirty(&self, s: &Settings) -> bool {
        self.initial.keymap != s.keymap
            || self.initial.ring_shortcuts != s.ring_shortcuts
            || self.initial.gamepad_enabled != s.gamepad_enabled
    }
}
pub(crate) enum SmallWindow {
    None,
    KeyPick(KeyPick),
    InputAdd(InputAdd),
    GestureDraw(GestureDraw),
    Confirm(Confirm),
}
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum EntryMode {
    Capture,
    Text,
}
pub(crate) struct KeyPick {
    pub action: KeyAction,
    pub mode: EntryMode,
    pub value: KeyValue,
    pub remove_peers: bool,
    pub modifiers: [bool; 3],
    pub(crate) preview: Option<KeyPreview>,
}
#[derive(Clone, PartialEq)]
pub(crate) enum KeyValue {
    Chosen(String),
    Rejected(String),
}
impl KeyPick {
    pub fn new(action: KeyAction) -> Self {
        Self {
            action,
            mode: EntryMode::Capture,
            value: KeyValue::Chosen(String::new()),
            remove_peers: false,
            modifiers: [false; 3],
            preview: None,
        }
    }
    pub fn key_text(&self) -> &str {
        match &self.value {
            KeyValue::Chosen(t) => t,
            KeyValue::Rejected(_) => "",
        }
    }
    pub fn display(&self) -> &str {
        match &self.value {
            KeyValue::Chosen(t) | KeyValue::Rejected(t) => t,
        }
    }
    pub fn text_mut(&mut self) -> &mut String {
        if matches!(self.value, KeyValue::Rejected(_)) {
            self.value = KeyValue::Chosen(String::new());
            self.preview = None;
        }
        let KeyValue::Chosen(text) = &mut self.value else {
            unreachable!()
        };
        text
    }
    pub fn select(&mut self, text: String) {
        if self.value != KeyValue::Chosen(text.clone()) {
            self.remove_peers = false;
            self.preview = None;
            self.value = KeyValue::Chosen(text);
        }
    }
    pub fn reject(&mut self, message: String) {
        self.remove_peers = false;
        self.preview = None;
        self.value = KeyValue::Rejected(message);
    }
}

pub(crate) struct InputAdd {
    pub target: Target,
    pub kind: route::AssignmentInput,
    pub screens: Vec<Screen>,
    pub available: Vec<Screen>,
    pub selected: Option<change::Input>,
}
pub(crate) struct GestureDraw {
    pub add: InputAdd,
    pub points: Vec<egui::Pos2>,
    pub pattern: Vec<MouseGestureDirection>,
    pub replace: bool,
}
pub(crate) enum Confirm {
    Discard,
    Remove(change::Request),
}
pub(crate) struct Cache {
    pub rows: std::sync::Arc<Vec<super::super::by_operation::Row>>,
    pub categories: Vec<&'static str>,
    pub overlaps: std::sync::Arc<std::collections::HashMap<(KeyAction, Chord), String>>,
    pub used: std::sync::Arc<std::collections::HashSet<Chord>>,
    pub keymap: std::sync::Arc<Keymap>,
    pub conflicts: std::sync::Arc<Vec<crate::keymap::BindingConflict>>,
}
pub(crate) fn cache(s: &Settings, state: &mut State) {
    if state.cache.is_none() {
        let mut temporary = PreferencesState::for_commit(
            s,
            #[cfg(windows)]
            &[],
        );
        let mut rows = super::super::by_operation::build(&mut temporary);
        for row in std::sync::Arc::make_mut(&mut rows) {
            row.gestures.sort_by(|a, b| match (&a.input, &b.input) {
                (model::Input::Gesture(a), model::Input::Gesture(b)) => {
                    compare_mouse_gesture_patterns(a, b)
                }
                _ => std::cmp::Ordering::Equal,
            });
        }
        let mut categories: Vec<_> = rows.iter().map(|r| r.category).collect();
        categories.sort();
        categories.dedup();
        let keymap = Keymap::for_assignment_preview(&s.keymap);
        let conflicts = keymap.presented_binding_conflicts();
        let mut overlaps = std::collections::HashMap::new();
        for c in &conflicts {
            for a in std::iter::once(c.action).chain(c.other_action) {
                overlaps.entry((a, c.chord)).or_insert_with(|| {
                    super::super::key_status::overlap_message(&keymap, &conflicts, a, c.chord)
                        .unwrap_or_default()
                });
            }
        }
        let used = KeyAction::all()
            .iter()
            .flat_map(|&a| keymap.effective_chords(a))
            .collect();
        state.cache = Some(Cache {
            rows,
            categories,
            overlaps: std::sync::Arc::new(overlaps),
            used: std::sync::Arc::new(used),
            keymap: std::sync::Arc::new(keymap),
            conflicts: std::sync::Arc::new(conflicts),
        });
    }
}
pub(crate) fn action(t: &Target) -> RingActionId {
    match t {
        Target::Key(k) => RingActionId::Key(*k),
        Target::Ring { action, .. } => action.clone(),
    }
}
pub(crate) fn screen_of(t: &Target) -> Screen {
    match t {
        Target::Key(k) => route::action_screens(*k)
            .first()
            .copied()
            .unwrap_or(Screen::Grid),
        Target::Ring { context, .. } => route::screen_for_context(*context),
    }
}
pub(crate) fn add(
    s: &Settings,
    state: &State,
    t: &Target,
    kind: route::AssignmentInput,
) -> InputAdd {
    let mut temporary = PreferencesState::for_commit(
        s,
        #[cfg(windows)]
        &[],
    );
    temporary.operation_view.filters.filter_screen = state.filters.screen;
    super::super::by_operation::select_targets(&mut temporary, t);
    let available: Vec<_> = Screen::all()
        .filter(|&screen| super::super::row_owner::accepts(t, screen, kind, OPEN))
        .collect();
    let screens = temporary
        .operation_view
        .targets
        .into_iter()
        .filter(|screen| available.contains(screen))
        .collect();
    InputAdd {
        target: t.clone(),
        kind,
        screens,
        available,
        selected: None,
    }
}
pub(crate) fn request(a: &InputAdd) -> Option<change::Request> {
    let input = a.selected.clone()?;
    Some(change::Request::Assign(
        a.screens
            .iter()
            .map(|&s| change::Assignment {
                destination: change::Destination::Screen(s),
                input: input.clone(),
                choice: change::Choice::Action(action(&a.target)),
            })
            .collect(),
    ))
}

pub(crate) struct KeyPreview {
    pub text: String,
    pub addition: Result<change::KeyAddition, change::KeyError>,
    pub keep: Result<crate::keymap::KeymapSettings, change::KeyError>,
    pub remove: Result<crate::keymap::KeymapSettings, change::KeyError>,
    pub(super) notices: Vec<super::super::key_status::Notice>,
    pub slot_message: Option<String>,
    pub overlap: Option<String>,
    pub owners: Vec<KeyAction>,
}
pub(crate) fn key_preview(s: &Settings, k: &mut KeyPick) {
    if k.preview.as_ref().is_some_and(|p| p.text == k.key_text()) {
        return;
    }
    let addition = change::key_addition(&s.keymap, k.action, k.key_text());
    let keep = change::add_key(&s.keymap, k.action, k.key_text(), false);
    let remove = change::add_key(&s.keymap, k.action, k.key_text(), true);
    let map = Keymap::for_assignment_preview(keep.as_ref().unwrap_or(&s.keymap));
    let conflicts = map.presented_binding_conflicts();
    let owners = addition
        .as_ref()
        .map(|a| {
            controls::actions_for_chord(&Keymap::for_assignment_preview(&s.keymap), a.chord, None)
        })
        .unwrap_or_default();
    let notices = super::super::key_status::notices(&conflicts, k.action);
    let slot_message =
        controls::command_slot_message(&conflicts, k.action, k.key_text()).map(|m| m.0);
    let overlap = addition.as_ref().ok().and_then(|a| {
        super::super::key_status::overlap_message(&map, &conflicts, k.action, a.chord)
    });
    k.preview = Some(KeyPreview {
        text: k.key_text().to_owned(),
        addition,
        keep,
        remove,
        notices,
        slot_message,
        overlap,
        owners,
    });
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AssignmentFilter {
    #[default]
    All,
    Any,
    Keys,
    Mouse,
    Gestures,
    Ring,
    ChangedKeys,
    Conflicts,
}
impl AssignmentFilter {
    pub const ALL: [Self; 8] = [
        Self::All,
        Self::Any,
        Self::Keys,
        Self::Mouse,
        Self::Gestures,
        Self::Ring,
        Self::ChangedKeys,
        Self::Conflicts,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "すべて",
            Self::Any => "どれかあり",
            Self::Keys => "キーあり",
            Self::Mouse => "マウスあり",
            Self::Gestures => "ジェスチャあり",
            Self::Ring => "リングあり",
            Self::ChangedKeys => "キーを変更済み",
            Self::Conflicts => "キーが重なっている",
        }
    }
}
