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
    if !finish_key_edit(s) {
        return false;
    }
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
pub(super) fn remove_peer_key(s: &mut PreferencesState, peer: KeyAction, chord: Chord) -> bool {
    let cache = s.command_keymap();
    let mut chords = cache.keymap.effective_chords(peer);
    if !chords.contains(&chord) {
        return false;
    }
    chords.retain(|&c| c != chord);
    let remaining = chords
        .iter()
        .map(|c| c.display_name())
        .collect::<Vec<_>>()
        .join("、");
    if let Err(error) = model::write_keys(&mut s.settings.keymap, peer, chords) {
        s.command_edit_error = Some(error);
        return false;
    }
    let settings = s.settings.keymap.clone();
    if let OperationEdit::Keys(key) = &mut s.operation_edit {
        key.original = settings;
    }
    let name = controls::contextual_key_action_label(peer);
    s.operation_view.peer_notice = Some(format!(
        "『{}』から {} を外しました。{}",
        name,
        chord.display_name(),
        if remaining.is_empty() {
            "残りのキーはありません".to_owned()
        } else {
            format!("残りのキー: {}", remaining)
        }
    ));
    true
}
pub(super) fn peer_remove_button(
    ui: &mut egui::Ui,
    s: &mut PreferencesState,
    peer: KeyAction,
    chord: Chord,
) -> bool {
    if !s
        .command_keymap()
        .keymap
        .effective_chords(peer)
        .contains(&chord)
    {
        return false;
    }
    let button = ui.button("相手から外す");
    access(
        &button,
        format!(
            "相手から外す: {} / {}",
            controls::contextual_key_action_label(peer),
            chord.display_name()
        ),
    );
    if button.clicked() && remove_peer_key(s, peer, chord) {
        ui.ctx().request_discard("peer binding removed");
        return true;
    }
    false
}
pub(super) const RESERVED_OVERLAP_MESSAGE: &str = "解除できない固定操作と同じキーへの割り当てです。競合をなくすには、割り当てた側を変更または解除してください。このままだと、画面や状態によって動く操作が変わります。両方動くこともあります";
pub(super) const OVERLAP_MESSAGE: &str =
    "このままだと、画面や状態によって動く操作が変わります。両方動くこともあります";
pub(super) fn overlap_message(
    keymap: &Keymap,
    conflicts: &[BindingConflict],
    action: KeyAction,
    chord: Chord,
) -> Option<String> {
    let related: Vec<_> = conflicts
        .iter()
        .filter(|c| c.chord == chord && (c.action == action || c.other_action == Some(action)))
        .collect();
    if related.is_empty() {
        return None;
    }
    let mut winner = None;
    let mut screen = None;
    for conflict in related {
        let peer = if conflict.action == action {
            conflict.other_action
        } else {
            Some(conflict.action)
        };
        let Some(peer) = peer else {
            return Some(OVERLAP_MESSAGE.into());
        };
        let context = if action.context() == crate::keymap::KeyContext::Global {
            peer.context()
        } else {
            action.context()
        };
        let order: Vec<_> =
            crate::app::operation_script_runtime::script_slot_actions(context).collect();
        if !order.contains(&action) || !order.contains(&peer) {
            return Some(OVERLAP_MESSAGE.into());
        }
        let owners: Vec<_> = KeyAction::all()
            .iter()
            .copied()
            .filter(|&key| {
                key.is_user_facing()
                    && crate::keymap::actions_can_overlap(action, key)
                    && crate::keymap::actions_can_overlap(peer, key)
                    && keymap.effective_chords(key).contains(&conflict.chord)
            })
            .collect();
        if owners.len() != 2
            || !owners.contains(&action)
            || !owners.contains(&peer)
            || conflicts
                .iter()
                .any(|c| c.chord == conflict.chord && c.reserved_kind.is_some())
        {
            return Some(OVERLAP_MESSAGE.into());
        }
        let first = order.into_iter().find(|k| owners.contains(k)).unwrap();
        if winner.is_some_and(|old| old != first) || screen.is_some_and(|old| old != context) {
            return Some(OVERLAP_MESSAGE.into());
        }
        winner = Some(first);
        screen = Some(context);
    }
    let place = screen.unwrap();
    let name = controls::contextual_key_action_label(winner.unwrap());
    Some(if place == crate::keymap::KeyContext::Global {
        format!("『{}』が優先されます", name)
    } else {
        format!("{}では『{}』が優先されます", place.description(), name)
    })
}
pub(super) fn action_overlap_message(
    messages: &std::collections::HashMap<(KeyAction, Chord), String>,
    keymap: &Keymap,
    action: KeyAction,
) -> Option<String> {
    let values: Vec<_> = keymap
        .effective_chords(action)
        .into_iter()
        .filter_map(|chord| messages.get(&(action, chord)))
        .collect();
    let first = values.first()?;
    Some(if values.iter().all(|m| m == first) {
        (*first).clone()
    } else {
        OVERLAP_MESSAGE.into()
    })
}
pub(super) fn draw_overlap_message(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    action: KeyAction,
) {
    let cache = state.command_keymap();
    if let Some(message) = action_overlap_message(&cache.overlap_messages, &cache.keymap, action) {
        ui.label(message);
    }
}

pub(super) fn draw_notices(
    ui: &mut egui::Ui,
    s: &mut PreferencesState,
    conflicts: &[BindingConflict],
    action: KeyAction,
) -> bool {
    if let Some(message) = &s.operation_view.peer_notice {
        ui.add(egui::Label::new(message).wrap());
    }
    let preview = if s.operation_edit.key_action() == Some(action) {
        controls::preview_command_editor_conflicts(s, action, conflicts);
        s.operation_view.cache.preview.clone()
    } else {
        None
    };
    let cache = s.command_keymap();
    let conflicts = preview
        .as_ref()
        .map_or(conflicts, |p| p.conflicts.as_slice());
    let keymap = preview.as_ref().map_or(&cache.keymap, |p| &p.keymap);
    for chord in keymap.effective_chords(action) {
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
                moved |= peer_remove_button(ui, s, peer, n.chord);
            }
        });
        if moved {
            return true;
        }
    }
    if !s.operation_edit.key_open() {
        draw_overlap_message(ui, s, action);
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
