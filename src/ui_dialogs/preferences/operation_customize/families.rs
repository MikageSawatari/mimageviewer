use super::*;
use std::collections::BTreeSet;
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Entry {
    Action(usize),
    Family { id: usize, members: Vec<usize> },
}
/// Preserve the first member's position; callers can exclude the initially pinned row.
pub(super) fn arrange<T>(
    rows: &[T],
    action: impl Fn(&T) -> Option<KeyAction>,
    open: &BTreeSet<usize>,
) -> Vec<Entry> {
    let ids: Vec<_> = rows
        .iter()
        .map(|row| action(row).and_then(crate::keymap::operation_family))
        .collect();
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for (index, id) in ids.iter().copied().enumerate() {
        if let Some(id) = id {
            if !seen.insert(id) {
                continue;
            }
            let members: Vec<_> = ids
                .iter()
                .enumerate()
                .filter_map(|(i, &value)| (value == Some(id)).then_some(i))
                .collect();
            result.push(Entry::Family {
                id,
                members: members.clone(),
            });
            if open.contains(&id) {
                result.extend(members.into_iter().map(Entry::Action));
            }
        } else {
            result.push(Entry::Action(index));
        }
    }
    result
}
