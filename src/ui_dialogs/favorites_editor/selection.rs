use std::collections::HashSet;
use std::sync::mpsc;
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
    pub(super) model_presence: ModelPresence,
    pub(super) caption_model_presence: ModelPresence,
    selected_ids: HashSet<Uuid>,
    last: Option<Uuid>,
    anchor: Option<Uuid>,
    // Only UUIDs are retained between frames. The old order locates the neighbor of a removed row.
    previous_order: Vec<Uuid>,
}

#[derive(Default, Debug)]
pub(super) enum ModelPresence {
    #[default]
    Unrequested,
    Pending(mpsc::Receiver<bool>),
    Checked(Option<bool>),
}

impl ModelPresence {
    fn begin(&mut self) -> Option<mpsc::Sender<bool>> {
        if !matches!(self, Self::Unrequested) {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        *self = Self::Pending(rx);
        Some(tx)
    }

    fn poll(&mut self) -> Option<bool> {
        if let Self::Pending(rx) = self {
            match rx.try_recv() {
                Ok(present) => *self = Self::Checked(Some(present)),
                Err(mpsc::TryRecvError::Disconnected) => *self = Self::Checked(None),
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        self.known()
    }

    fn known(&self) -> Option<bool> {
        match self {
            Self::Checked(present) => *present,
            _ => None,
        }
    }
}

impl FavoritesEditorState {
    pub(in crate::ui_dialogs) fn begin_model_query(&mut self) -> Option<mpsc::Sender<bool>> {
        self.model_presence.begin()
    }
    pub(in crate::ui_dialogs) fn model_index_present(&mut self) -> Option<bool> {
        self.model_presence.poll()
    }
    #[cfg(test)]
    pub(super) fn known_model_presence(&self) -> Option<bool> {
        self.model_presence.known()
    }
    pub(super) fn begin_caption_model_query(&mut self) -> Option<mpsc::Sender<bool>> {
        self.caption_model_presence.begin()
    }
    pub(super) fn caption_model_index_present(&mut self) -> Option<bool> {
        self.caption_model_presence.poll()
    }
    #[cfg(test)]
    pub(super) fn known_caption_model_presence(&self) -> Option<bool> {
        self.caption_model_presence.known()
    }

    pub(super) fn reconcile(&mut self, order: &[Uuid]) {
        let old_position = self
            .last
            .filter(|id| self.selected_ids.contains(id))
            .and_then(|id| self.previous_order.iter().position(|old| *old == id))
            .or_else(|| {
                self.previous_order
                    .iter()
                    .position(|id| self.selected_ids.contains(id))
            });
        self.selected_ids.retain(|id| order.contains(id));
        if self.selected_ids.is_empty() {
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
            self.last = order
                .iter()
                .copied()
                .find(|id| self.selected_ids.contains(id));
        }
        if self.anchor.is_none_or(|id| !order.contains(&id)) {
            self.anchor = self.last;
        }
        self.previous_order = order.to_vec();
    }

    pub(super) fn contains(&self, id: Uuid) -> bool {
        self.selected_ids.contains(&id)
    }

    pub(super) fn targets(&self, order: &[Uuid]) -> Vec<Uuid> {
        order
            .iter()
            .copied()
            .filter(|id| self.selected_ids.contains(id))
            .collect()
    }

    pub(super) fn select_single(&mut self, id: Uuid) {
        self.selected_ids.clear();
        self.selected_ids.insert(id);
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
            self.selected_ids = order[start.min(end)..=start.max(end)]
                .iter()
                .copied()
                .collect();
            self.last = Some(id);
        } else if ctrl {
            if !self.selected_ids.remove(&id) || self.selected_ids.is_empty() {
                self.selected_ids.insert(id);
            }
            self.last = Some(id);
            self.anchor = Some(id);
        } else {
            self.select_single(id);
        }
    }

    pub(super) fn select_all(&mut self, order: &[Uuid]) {
        self.selected_ids = order.iter().copied().collect();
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
