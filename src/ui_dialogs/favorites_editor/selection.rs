use std::collections::HashSet;
use uuid::Uuid;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum Tab {
    #[default]
    Favorites,
    Index,
    Idle,
}

#[derive(Default, Debug)]
pub(crate) struct FavoritesEditorState {
    pub(crate) tab: Tab,
    pub(super) estimate: super::idle_tab::Estimate,
    pub(super) model_index_present: Option<bool>,
    selected: HashSet<Uuid>,
    last: Option<Uuid>,
    anchor: Option<Uuid>,
    // Only UUIDs are retained between frames. The old order locates the neighbor of a removed row.
    previous_order: Vec<Uuid>,
}

impl FavoritesEditorState {
    pub(in crate::ui_dialogs) fn model_index_present(
        &mut self,
        read: impl FnOnce() -> bool,
    ) -> bool {
        *self.model_index_present.get_or_insert_with(read)
    }

    pub(super) fn reconcile(&mut self, order: &[Uuid]) {
        let old_position = self
            .last
            .filter(|id| self.selected.contains(id))
            .and_then(|id| self.previous_order.iter().position(|old| *old == id))
            .or_else(|| {
                self.previous_order
                    .iter()
                    .position(|id| self.selected.contains(id))
            });
        self.selected.retain(|id| order.contains(id));
        if self.selected.is_empty() {
            // Find the next surviving UUID in the previous order. A numeric position
            // in the new list would skip neighbors when several preceding rows vanished.
            let neighbor = if let Some(position) = old_position {
                self.previous_order[position..]
                    .iter()
                    .find(|id| order.contains(id))
                    .or_else(|| order.last())
            } else {
                order.first()
            };
            if let Some(&id) = neighbor {
                self.select_single(id);
            }
        }
        if self.last.is_none_or(|id| !order.contains(&id)) {
            self.last = order.iter().copied().find(|id| self.selected.contains(id));
        }
        if self.anchor.is_none_or(|id| !order.contains(&id)) {
            self.anchor = self.last;
        }
        self.previous_order = order.to_vec();
    }

    pub(super) fn contains(&self, id: Uuid) -> bool {
        self.selected.contains(&id)
    }

    pub(super) fn targets(&self, order: &[Uuid]) -> Vec<Uuid> {
        order
            .iter()
            .copied()
            .filter(|id| self.selected.contains(id))
            .collect()
    }

    pub(super) fn select_single(&mut self, id: Uuid) {
        self.selected.clear();
        self.selected.insert(id);
        self.last = Some(id);
        self.anchor = Some(id);
    }

    pub(super) fn click(&mut self, order: &[Uuid], id: Uuid, ctrl: bool, shift: bool) {
        if shift {
            let Some(end) = order.iter().position(|&candidate| candidate == id) else {
                return;
            };
            let start = self
                .anchor
                .or(self.last)
                .and_then(|id| order.iter().position(|&candidate| candidate == id))
                .unwrap_or(end);
            self.selected = order[start.min(end)..=start.max(end)]
                .iter()
                .copied()
                .collect();
            self.last = Some(id);
        } else if ctrl {
            if !self.selected.remove(&id) || self.selected.is_empty() {
                self.selected.insert(id);
            }
            self.last = Some(id);
            self.anchor = Some(id);
        } else {
            self.select_single(id);
        }
    }

    pub(super) fn select_all(&mut self, order: &[Uuid]) {
        self.selected = order.iter().copied().collect();
        if self.last.is_none() {
            self.last = order.first().copied();
        }
        if self.anchor.is_none() {
            self.anchor = self.last;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_range_toggle_reorder_and_neighbor_use_uuids() {
        let [a, b, c, d] = [1, 2, 3, 4].map(Uuid::from_u128);
        let mut state = FavoritesEditorState::default();
        state.reconcile(&[a, b, c, d]);
        state.click(&[a, b, c, d], a, true, false);
        assert_eq!(state.targets(&[a, b, c, d]), [a]);
        state.click(&[a, b, c, d], c, false, true);
        assert_eq!(state.targets(&[a, b, c, d]), [a, b, c]);
        state.click(&[a, b, c, d], b, true, false);
        assert_eq!(state.targets(&[a, b, c, d]), [a, c]);
        state.reconcile(&[d, c, b, a]);
        assert_eq!(state.targets(&[d, c, b, a]), [c, a]);
        state.select_single(c);
        state.reconcile(&[d, b, a]);
        assert_eq!(state.targets(&[d, b, a]), [b]);
        state.select_single(a);
        state.reconcile(&[d, b]);
        assert_eq!(state.targets(&[d, b]), [b]);
        state.reconcile(&[]);
        assert!(state.targets(&[]).is_empty());
        state.reconcile(&[d]);
        assert_eq!(state.targets(&[d]), [d]);
    }
    #[test]
    fn selection_after_noncontiguous_deletion_uses_next_surviving_uuid() {
        let [a, b, c, d, e] = [1, 2, 3, 4, 5].map(Uuid::from_u128);
        let mut state = FavoritesEditorState::default();
        state.reconcile(&[a, b, c, d, e]);
        state.click(&[a, b, c, d, e], c, true, false);
        state.reconcile(&[b, d, e]);
        assert_eq!(state.targets(&[b, d, e]), [d]);
    }
}
