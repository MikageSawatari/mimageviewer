use super::*;
use crate::keymap::{BindingConflict, BindingConflictKind, Chord, Keymap};
pub(super) struct Notice {
    pub chord: Chord,
    pub kind: BindingConflictKind,
    pub peer: Option<KeyAction>,
    pub label: String,
}
pub(super) fn notices(conflicts: &[BindingConflict], action: KeyAction) -> Vec<Notice> {
    conflicts
        .iter()
        .filter(|c| c.action == action || c.other_action == Some(action))
        .map(|c| {
            let peer = if c.action == action {
                c.other_action
            } else {
                Some(c.action)
            };
            let label = peer
                .map(controls::contextual_key_action_label)
                .unwrap_or_else(|| c.reserved_kind.map_or("固定キー", |r| r.label()).to_owned());
            Notice {
                chord: c.chord,
                kind: c.kind,
                peer,
                label,
            }
        })
        .collect()
}
pub(super) fn description(notices: &[Notice]) -> String {
    notices
        .iter()
        .map(|n| format!("重なり: {}", n.label))
        .collect::<Vec<_>>()
        .join("、")
}
pub(super) fn clear_filters(s: &mut PreferencesState) {
    s.operation_view.filters.command_filter.clear();
    s.operation_view.filters.command_key_filter.clear();
    s.operation_view.filters.filter_screen = None;
    s.operation_view.filters.category.clear();
    s.operation_view.filters.input_filter = 0;
    s.operation_view.filters.command_assignment_filter = CommandAssignmentFilter::All;
}
pub(super) fn open_peer(s: &mut PreferencesState, action: KeyAction) -> bool {
    change_tab(s, OperationCustomizeTab::Commands);
    cancel_capture(s);
    clear_filters(s);
    operation_customize::close_edit(s);

    let target = controls::OperationOverviewTarget::Key(action);
    by_operation::select_targets(s, &target);
    s.operation_view.selected = Some(target);
    operation_customize::open_key_edit(s, action);
    s.operation_view.reveal_selected = true;
    true
}
pub(super) fn draw_notices(
    ui: &mut egui::Ui,
    s: &mut PreferencesState,
    conflicts: &[BindingConflict],
    action: KeyAction,
) -> bool {
    let cache = s.command_keymap();
    for chord in cache.keymap.effective_chords(action) {
        if let Some((message, false)) =
            controls::command_slot_message(conflicts, action, &chord.display_name())
        {
            ui.label(format!("{}: {}", chord.display_name(), message));
        }
    }
    for n in notices(conflicts, action) {
        let mut moved = false;
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!(
                    "{}: {} — {}",
                    n.chord.display_name(),
                    controls::binding_conflict_kind_label(n.kind),
                    n.label
                ),
            )
            .on_hover_text(controls::binding_conflict_kind_help(n.kind));
            if let Some(peer) = n.peer {
                let r = ui.button("相手を開く");
                access(&r, format!("相手を開く: {}", n.label));
                if r.clicked() {
                    moved = open_peer(s, peer);
                }
            }
        });
        if moved {
            return true;
        }
    }
    false
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CandidateState {
    Assigned,
    NeedsReplacement,
}
impl CandidateState {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Assigned => "割り当て済み",
            Self::NeedsReplacement => "置き換えが必要",
        }
    }
}
pub(super) fn candidate_state(
    keymap: &Keymap,
    action: KeyAction,
    chord: Option<Chord>,
) -> Option<CandidateState> {
    let chord = chord?;
    let values = keymap.effective_chords(action);
    if values.contains(&chord) {
        Some(CandidateState::Assigned)
    } else if values.len() >= 3 {
        Some(CandidateState::NeedsReplacement)
    } else {
        None
    }
}
