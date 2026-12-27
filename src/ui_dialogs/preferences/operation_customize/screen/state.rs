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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tab {
    Operations,
    Input,
    Settings,
}
impl Tab {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::Operations => "操作から探す",
            Self::Input => "入力から決める",
            Self::Settings => "動きの設定",
        }
    }
}
pub(crate) enum Reveal {
    Operation(Target),
    Input(model::Input),
}
pub(crate) struct State {
    pub tab: Tab,
    pub input: model::Input,
    pub inspected: Option<Chord>,
    pub selected: Option<Target>,
    pub filters: Filters,
    pub small: SmallWindow,
    pub reveal: Option<Reveal>,
    pub(crate) cache: Option<Cache>,
    pub(crate) initial: OperationCustomizeBundle,
}
impl State {
    pub(super) fn revealed_operation(&self) -> Option<&Target> {
        match &self.reveal {
            Some(Reveal::Operation(target)) => Some(target),
            _ => None,
        }
    }
    pub fn new(settings: &Settings) -> Self {
        Self {
            tab: Tab::Operations,
            input: model::Input::Button(MouseButtonSlot::Back),
            inspected: None,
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
            || !change::assignments_equal(&self.initial.ring_shortcuts, &s.ring_shortcuts)
            || self.initial.gamepad_enabled != s.gamepad_enabled
            || self.initial.fullscreen_primary_click != s.fullscreen_primary_click
    }
}
pub(crate) enum SmallWindow {
    None,
    KeyPick(KeyPick),
    InputAdd(InputAdd),
    GestureDraw(GestureDraw),
    Confirm(Confirm),
    ActionPick(super::action_pick::Draft),
    RightDrag(Vec<(RightDragContext, RightDragMode)>),
}
impl SmallWindow {
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::KeyPick(_) => "key_pick",
            Self::InputAdd(_) => "input_add",
            Self::GestureDraw(_) => "gesture_draw",
            Self::Confirm(_) => "confirm",
            Self::ActionPick(_) => "action_pick",
            Self::RightDrag(_) => "right_drag",
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum EntryMode {
    Capture,
    Text,
}
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum KeyPurpose {
    Assign,
    Inspect,
}
pub(crate) struct KeyPick {
    pub purpose: KeyPurpose,
    pub action: KeyAction,
    pub mode: EntryMode,
    pub value: KeyValue,
    pub remove_peers: bool,
    pub modifiers: [bool; 3],
    pub(super) egui_held: [bool; 3],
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
            purpose: KeyPurpose::Assign,
            action,
            mode: EntryMode::Capture,
            value: KeyValue::Chosen(String::new()),
            remove_peers: false,
            modifiers: [false; 3],
            egui_held: [false; 3],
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
pub(crate) enum GestureUse {
    Assign,
    New,
    Redraw(Vec<MouseGestureDirection>),
}
pub(crate) struct GestureDraw {
    pub purpose: GestureUse,
    pub add: InputAdd,
    pub points: Vec<egui::Pos2>,
    pub pattern: Vec<MouseGestureDirection>,
    pub replace: bool,
}
pub(crate) enum Confirm {
    Reset(std::sync::Arc<super::settings_page::ResetDraft>),
    Discard,
    Remove(change::Request),
    Change {
        title: String,
        request: change::Request,
    },
}
pub(crate) type KeyOwners = std::collections::HashMap<Chord, Vec<KeyAction>>;

pub(crate) struct Cache {
    pub resets: [std::sync::Arc<super::settings_page::ResetDraft>; 2],
    pub input_summaries: std::collections::HashMap<String, String>,
    pub patterns: Vec<Vec<MouseGestureDirection>>,
    pub rows: std::sync::Arc<Vec<super::super::catalog::Row>>,
    pub categories: Vec<&'static str>,
    pub overlaps: std::sync::Arc<std::collections::HashMap<(KeyAction, Chord), String>>,
    pub key_owners: std::sync::Arc<KeyOwners>,
    pub keymap: std::sync::Arc<Keymap>,
    pub conflicts: std::sync::Arc<Vec<crate::keymap::BindingConflict>>,
}
pub(crate) fn cache(s: &Settings, state: &mut State) {
    if state.cache.is_none() {
        let mut rows = super::super::catalog::build(s, OPEN);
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
        let mut key_owners = KeyOwners::new();
        for &action in KeyAction::all() {
            for chord in keymap.effective_chords(action) {
                key_owners.entry(chord).or_default().push(action);
            }
        }
        let patterns = change::gesture_patterns(&s.ring_shortcuts, OPEN);
        let input_summaries = super::input::summaries(s, &patterns);
        state.cache = Some(Cache {
            resets: [
                std::sync::Arc::new(super::settings_page::reset(s, true)),
                std::sync::Arc::new(super::settings_page::reset(s, false)),
            ],
            patterns,
            input_summaries,
            rows,
            categories,
            overlaps: std::sync::Arc::new(overlaps),
            key_owners: std::sync::Arc::new(key_owners),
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
    let available: Vec<_> = Screen::all()
        .filter(|&screen| super::super::row_owner::accepts(t, screen, kind, OPEN))
        .collect();
    let screens = super::super::catalog::select_targets(s, OPEN, state.filters.screen, t)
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
    pub relinquished_owners: Vec<KeyAction>,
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
    let relinquished_owners = addition
        .as_ref()
        .ok()
        .filter(|_| keep.is_ok())
        .map(|addition| {
            owners
                .iter()
                .copied()
                .filter(|&owner| {
                    owner != k.action && !map.effective_chords(owner).contains(&addition.chord)
                })
                .collect()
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
        relinquished_owners,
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
    Inactive,
}
impl AssignmentFilter {
    pub const ALL: [Self; 9] = [
        Self::All,
        Self::Any,
        Self::Keys,
        Self::Mouse,
        Self::Gestures,
        Self::Ring,
        Self::ChangedKeys,
        Self::Conflicts,
        Self::Inactive,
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
            Self::Inactive => "働いていない割り当てあり",
        }
    }
}
