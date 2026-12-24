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
        close_edit(self);
        match editor {
            Some(OperationAssignmentEditor {
                target: OperationAssignmentTarget::Key(a),
                ..
            }) => open_key_edit(self, a),
            Some(OperationAssignmentEditor {
                target: OperationAssignmentTarget::Chord(c),
                ..
            }) => self.operation_view.key_input = c.display_name(),
            Some(a) => self.operation_edit = OperationEdit::Assignment(a),
            None => {}
        }
    }
}

/// One event consumer, called after fields have had a chance to claim focus.
pub(crate) fn capture(ctx: &egui::Context, state: &mut PreferencesState, blocked: bool) {
    if blocked || !state.operation_edit.capturing() {
        return;
    }
    if ctx.wants_keyboard_input() {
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
