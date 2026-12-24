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
}

#[derive(Default, Clone, Debug)]
pub(crate) enum OperationEdit {
    #[default]
    Idle,
    Keys(KeyEdit),
    InputCapture,
    Assignment(OperationAssignmentEditor),
    Recording(OperationMouseGestureRecorder),
    Drawn(OperationMouseGestureRecorder),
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
    pub fn assignment(&self) -> Option<OperationAssignmentEditor> {
        match self {
            Self::Assignment(a) => Some(a.clone()),
            Self::Keys(k) => Some(OperationAssignmentEditor {
                target: OperationAssignmentTarget::Key(k.action),
                tab: OperationAssignmentTab::Keyboard,
            }),
            _ => None,
        }
    }
    pub fn proposal(&self) -> Option<&model::Proposal> {
        if let Self::Confirmation(p) = self {
            Some(p)
        } else {
            None
        }
    }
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
    state.operation_edit = OperationEdit::Idle;
    state.operation_assignment_keyboard_context = None;
    state.command_edit_error = None;
    state.command_edit_notice = None;
}
pub(crate) fn open_key_edit(state: &mut PreferencesState, action: KeyAction) {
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
    });
}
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
    pub(crate) fn set_operation_assignment(&mut self, editor: Option<OperationAssignmentEditor>) {
        let screen = match &editor {
            Some(OperationAssignmentEditor {
                target: OperationAssignmentTarget::ScreenGesture { screen, .. },
                ..
            }) => Some(*screen),
            Some(OperationAssignmentEditor {
                target: OperationAssignmentTarget::MouseGesture { context, .. },
                ..
            }) if *context != RightDragContext::EditMode => {
                Some(route::screen_for_context(context.gesture_action_context()))
            }
            _ => self.operation_view.input_screen,
        };
        let input = match &editor {
            Some(OperationAssignmentEditor {
                target: OperationAssignmentTarget::MouseGesture { context, index },
                ..
            }) => {
                if *context == RightDragContext::EditMode {
                    Input::EditCommon
                } else {
                    self.settings
                        .ring_shortcuts
                        .mouse_gesture_profile(*context)
                        .bindings
                        .get(*index)
                        .map(|b| Input::Gesture(b.pattern.clone()))
                        .unwrap_or_else(|| self.operation_view.input.clone())
                }
            }
            Some(OperationAssignmentEditor {
                target: OperationAssignmentTarget::ScreenGesture { screen, index },
                ..
            }) => model::gesture_rows(&self.settings.ring_shortcuts, *screen)
                .get(*index)
                .map(|b| Input::Gesture(b.pattern.clone()))
                .unwrap_or_else(|| self.operation_view.input.clone()),
            _ => self.operation_view.input.clone(),
        };
        switch_candidate_target(self, input, screen, editor);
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
        match (&mut state.operation_edit, result) {
            (OperationEdit::Keys(k), Ok(label)) => {
                if let Some(i) = k.capture.take() {
                    if let Some(input) = k.inputs.get_mut(i) {
                        *input = label;
                    }
                }
            }
            (OperationEdit::InputCapture, Ok(label)) => {
                state.operation_view.key_input = label;
                close_edit(state);
            }
            (_, Err(error)) => {
                if let OperationEdit::Keys(k) = &mut state.operation_edit {
                    k.capture = None;
                } else {
                    close_edit(state);
                }
                state.command_edit_error = Some(error);
            }
            _ => {}
        }
    }
}

pub(crate) fn switch_candidate_target(
    state: &mut PreferencesState,
    input: Input,
    screen: Option<Screen>,
    editor: Option<OperationAssignmentEditor>,
) {
    close_edit(state);
    state.operation_view.input = input;
    state.operation_view.input_screen = screen;
    match editor {
        Some(OperationAssignmentEditor {
            target: OperationAssignmentTarget::Key(action),
            ..
        }) => open_key_edit(state, action),
        Some(editor) => state.operation_edit = OperationEdit::Assignment(editor),
        None => {}
    }
}

pub(crate) fn append_diagram_chord(state: &mut PreferencesState, action: KeyAction, chord: Chord) {
    let mut chords =
        match controls::parse_command_chord_inputs_for_editor(action, &state.key_edit().inputs) {
            Ok(v) => v,
            Err(error) => {
                state.command_edit_error = Some(error);
                return;
            }
        };
    if !chords.contains(&chord) {
        if chords.len() == 3 {
            state.command_edit_error = Some(format!(
                "{}のキーは3個までです。置換する欄を選んでください",
                crate::keymap::compact_key_action_label(action)
            ));
            return;
        }
        chords.push(chord);
    }
    state.key_edit_mut().inputs =
        std::array::from_fn(|i| chords.get(i).map(|c| c.display_name()).unwrap_or_default());
    if let Err(error) = model::write_keys(&mut state.settings.keymap, action, chords) {
        state.command_edit_error = Some(error);
        return;
    }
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
            let drawn = matches!(s.operation_edit, OperationEdit::Drawn(_));
            let opened_new_owner = s
                .operation_edit
                .key_action()
                .is_some_and(|a| Some(a) != previous_key);
            let screen_changed = self.filter_screen != s.operation_view.filters.filter_screen;
            if (!drawn && !opened_new_owner) || screen_changed {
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
