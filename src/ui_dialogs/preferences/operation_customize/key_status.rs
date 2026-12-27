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
