use super::*;
use crate::keymap::{Chord, KeymapSettings};

#[derive(Clone, Debug)]
pub(crate) struct KeyEdit {
    pub action: KeyAction,
    pub inputs: [String; 3],
    pub original_inputs: [String; 3],
    pub original: KeymapSettings,
    pub capture: Option<usize>,
    pub source: Option<Chord>,
    pub error_focus: Option<usize>,
}

#[derive(Default, Debug)]
pub(crate) enum OperationEdit {
    #[default]
    Idle,
    Keys(KeyEdit),
    InputCapture,
    Recording(OperationMouseGestureRecorder),
    Confirmation(model::Proposal),
}
impl OperationEdit {
    pub fn key_open(&self) -> bool {
        matches!(self, Self::Keys(_))
    }
    pub fn key_action(&self) -> Option<KeyAction> {
        if let Self::Keys(k) = self {
            Some(k.action)
        } else {
            None
        }
    }
    pub fn capturing(&self) -> bool {
        matches!(self, Self::InputCapture) || matches!(self, Self::Keys(k) if k.capture.is_some())
    }
    pub fn proposal(&self) -> Option<&model::Proposal> {
        if let Self::Confirmation(p) = self {
            Some(p)
        } else {
            None
        }
    }
    #[cfg(test)]
    pub fn proposal_mut(&mut self) -> Option<&mut model::Proposal> {
        if let Self::Confirmation(p) = self {
            Some(p)
        } else {
            None
        }
    }
    pub fn take_proposal(&mut self) -> Option<model::Proposal> {
        if self.proposal().is_some() {
            if let Self::Confirmation(p) = std::mem::take(self) {
                return Some(p);
            }
        }
        None
    }
    pub fn set_proposal(&mut self, p: Option<model::Proposal>) {
        *self = p.map(Self::Confirmation).unwrap_or_default();
    }
    pub fn recorder(&self) -> Option<&OperationMouseGestureRecorder> {
        if let Self::Recording(r) = self {
            Some(r)
        } else {
            None
        }
    }
    #[cfg(test)]
    pub fn recorder_mut(&mut self) -> Option<&mut OperationMouseGestureRecorder> {
        if let Self::Recording(r) = self {
            Some(r)
        } else {
            None
        }
    }
    pub fn set_recorder(&mut self, r: Option<OperationMouseGestureRecorder>) {
        *self = r.map(Self::Recording).unwrap_or_default();
    }
}

pub(crate) fn close_edit(state: &mut PreferencesState) {
    state.operation_view.peer_notice = None;
    state.operation_edit = OperationEdit::Idle;
    state.operation_assignment_keyboard_context = None;
    state.command_edit_error = None;
    state.command_edit_notice = None;
}
fn show_key_input_error(state: &mut PreferencesState, slot: usize, error: String) {
    let input = &state.key_edit().inputs[slot];
    state.command_edit_error = Some(format!("キー {}「{}」: {}", slot + 1, input, error));
    state.key_edit_mut().error_focus = Some(slot);
    state.command_edit_notice = None;
    state.operation_view.reveal_selected = true;
}
pub(crate) fn finish_key_edit(state: &mut PreferencesState) -> bool {
    let OperationEdit::Keys(key) = &state.operation_edit else {
        return true;
    };
    if key.inputs == key.original_inputs {
        close_edit(state);
        return true;
    }
    let action = key.action;
    let inputs = key.inputs.clone();
    let chords = match controls::parse_command_chord_inputs_indexed(action, &inputs) {
        Ok(chords) => chords,
        Err((slot, error)) => {
            show_key_input_error(state, slot, error);
            return false;
        }
    };
    if let Err(error) = model::write_keys(&mut state.settings.keymap, action, chords) {
        state.command_edit_error = Some(error);
        return false;
    }
    // Readers used by the rest of this render must see the keys just written.
    state.refresh_operation_revision();
    close_edit(state);
    true
}

pub(crate) fn open_key_edit(state: &mut PreferencesState, action: KeyAction) {
    if !finish_key_edit(state) {
        return;
    }
    state.operation_view.reveal_selected = true;
    close_edit(state);
    state.operation_assignment_keyboard_context = Some(action.context());
    let keymap = state.command_keymap();
    let labels = state
        .settings
        .keymap
        .override_chord_labels(action)
        .unwrap_or_else(|| keymap.keymap.chord_labels(action));
    state.operation_edit = OperationEdit::Keys(KeyEdit {
        action,
        inputs: std::array::from_fn(|i| labels.get(i).cloned().unwrap_or_default()),
        original_inputs: std::array::from_fn(|i| labels.get(i).cloned().unwrap_or_default()),
        original: state.settings.keymap.clone(),
        capture: None,
        source: None,
        error_focus: None,
    });
}
#[cfg(test)]
pub(crate) fn open_selected_key_edit(state: &mut PreferencesState) {
    if let Some(controls::OperationOverviewTarget::Key(action)) =
        state.operation_view.selected.clone()
    {
        open_key_edit(state, action);
    }
}
impl PreferencesState {
    pub(crate) fn key_edit(&self) -> &KeyEdit {
        let OperationEdit::Keys(k) = &self.operation_edit else {
            panic!("key editing requires a Keys owner")
        };
        k
    }
    pub(crate) fn key_edit_mut(&mut self) -> &mut KeyEdit {
        let OperationEdit::Keys(k) = &mut self.operation_edit else {
            panic!("key editing requires a Keys owner")
        };
        k
    }
}

/// One event consumer, called after fields have had a chance to claim focus.
pub(crate) fn capture(ctx: &egui::Context, state: &mut PreferencesState, blocked: bool) {
    if blocked || !state.operation_edit.capturing() {
        return;
    }
    if ctx.egui_wants_keyboard_input() {
        match &mut state.operation_edit {
            OperationEdit::Keys(k) => k.capture = None,
            OperationEdit::InputCapture => close_edit(state),
            _ => {}
        }
        return;
    }
    let action = state
        .operation_edit
        .key_action()
        .unwrap_or(KeyAction::GlobalOpenFolder);
    if let Some(result) = controls::poll_command_chord_capture(ctx, action, blocked) {
        use controls::CommandChordCapture::*;
        match (&mut state.operation_edit, result) {
            (OperationEdit::Keys(k), Captured(label)) => {
                state.operation_view.peer_notice = None;
                if let Some(i) = k.capture.take() {
                    if let Some(input) = k.inputs.get_mut(i) {
                        *input = label;
                    }
                }
            }
            (OperationEdit::InputCapture, Captured(label)) => {
                set_candidate_key(state, label);
                close_edit(state);
            }
            (_, outcome @ (Cancelled | Rejected(_))) => {
                if let OperationEdit::Keys(k) = &mut state.operation_edit {
                    k.capture = None;
                } else {
                    close_edit(state);
                }
                match outcome {
                    Cancelled => {
                        state.command_edit_error = None;
                        state.command_edit_notice =
                            Some("キー入力待ちをキャンセルしました。".into());
                    }
                    Rejected(error) => {
                        state.command_edit_error = Some(error);
                        state.command_edit_notice = None;
                    }
                    Captured(_) => unreachable!(),
                }
            }
            _ => {}
        }
    }
}

pub(crate) fn switch_candidate_target(
    state: &mut PreferencesState,
    input: Input,
    screen: Option<Screen>,
) {
    if !finish_key_edit(state) {
        return;
    }
    close_edit(state);
    if state.operation_view.input != input {
        clear_candidate_filters(state);
        state.operation_view.input = input;
    }
    state.operation_view.input_screen = screen;
}

pub(crate) fn append_diagram_chord(state: &mut PreferencesState, action: KeyAction, chord: Chord) {
    let mut chords =
        match controls::parse_command_chord_inputs_indexed(action, &state.key_edit().inputs) {
            Ok(v) => v,
            Err((slot, error)) => {
                show_key_input_error(state, slot, error);
                return;
            }
        };
    if chords.contains(&chord) {
        finish_key_edit(state);
        return;
    }
    if !chords.contains(&chord) {
        if chords.len() == 3 {
            state.command_edit_error = Some(format!(
                "{}のキーは3個までです。置換する欄を選んでください",
                row_owner::key_label(action)
            ));
            return;
        }
        chords.push(chord);
    }
    if let Err(error) = model::write_keys(&mut state.settings.keymap, action, chords.clone()) {
        state.command_edit_error = Some(error);
        return;
    }
    state.key_edit_mut().inputs =
        std::array::from_fn(|i| chords.get(i).map(|c| c.display_name()).unwrap_or_default());
    close_edit(state);
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Filters {
    pub filter_screen: Option<Screen>,
    pub category: String,
    pub input_filter: usize,
    pub command_filter: String,
    pub command_key_filter: String,
    pub command_assignment_filter: CommandAssignmentFilter,
    pub candidate_search: String,
    pub candidate_key_search: String,
    pub candidate_category: String,
    pub candidate_context: Option<crate::keymap::KeyContext>,
}
impl Filters {
    pub fn read(s: &PreferencesState) -> Self {
        s.operation_view.filters.clone()
    }
    pub fn finish(self, s: &mut PreferencesState, previous_key: Option<KeyAction>) {
        if self != s.operation_view.filters {
            let opened_new_owner = s
                .operation_edit
                .key_action()
                .is_some_and(|a| Some(a) != previous_key);
            let screen_changed = self.filter_screen != s.operation_view.filters.filter_screen;
            if !opened_new_owner {
                if !finish_key_edit(s) {
                    s.operation_view.filters = self;
                    return;
                }
                close_edit(s);
            }
            if screen_changed {
                if let Some(target) = s.operation_view.selected.clone() {
                    by_operation::select_targets(s, &target);
                }
            }
        }
    }
}

pub(crate) fn clear_candidate_filters(state: &mut PreferencesState) {
    state.operation_view.filters.candidate_search.clear();
    state.operation_view.filters.candidate_key_search.clear();
    state.operation_view.filters.candidate_category.clear();
}
pub(crate) fn set_candidate_key(state: &mut PreferencesState, key: String) {
    if state.operation_view.key_input != key {
        clear_candidate_filters(state);
        state.operation_view.key_input = key;
    }
}
