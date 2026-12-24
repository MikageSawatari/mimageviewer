use super::*;
use crate::ring_shortcut::{MouseGestureBinding, RingShortcutSettings};
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct DraftCache {
    source: Option<(
        crate::keymap::KeymapSettings,
        RingShortcutSettings,
        &'static [Screen],
    )>,
    pub revision: u64,
    pub in_operation_render: bool,
    pub rebuilds: [usize; 6],
    pub summaries: std::collections::HashMap<String, String>,
    pub inherited: Vec<(Screen, Input, String)>,
    pub preview: Option<(
        u64,
        KeyAction,
        [String; 3],
        Arc<Vec<crate::keymap::BindingConflict>>,
    )>,
    pub patterns: Option<Arc<Vec<Vec<MouseGestureDirection>>>>,
    pub profiles: Vec<(
        String,
        u64,
        Arc<Vec<MouseGestureBinding>>,
        Arc<Vec<egui::Id>>,
    )>,
}
impl PreferencesState {
    pub(crate) fn operation_revision(&mut self) -> u64 {
        self.operation_view.cache.revision
    }
    pub(crate) fn refresh_operation_revision(&mut self) -> u64 {
        let cache = &mut self.operation_view.cache;
        if cache.source.as_ref().is_none_or(|(k, r, s)| {
            k != &self.settings.keymap
                || r != &self.settings.ring_shortcuts
                || *s != self.assignment_screens
        }) {
            for (key, _, old, _) in &mut cache.profiles {
                let actual = if key.starts_with("legacy:") {
                    RightDragContext::all()
                        .iter()
                        .find(|c| format!("legacy:{c:?}") == *key)
                        .map(|c| {
                            self.settings
                                .ring_shortcuts
                                .mouse_gesture_profile(*c)
                                .bindings
                                .clone()
                        })
                } else {
                    self.settings
                        .ring_shortcuts
                        .screens
                        .get(key)
                        .map(|f| f.gestures.clone())
                };
                if let Some(actual) = actual {
                    if actual.len() == old.len() {
                        *old = Arc::new(actual);
                    }
                }
            }
            cache.source = Some((
                self.settings.keymap.clone(),
                self.settings.ring_shortcuts.clone(),
                self.assignment_screens,
            ));
            cache.revision += 1;
            cache.rebuilds[0] += 1;
            cache.summaries.clear();
            cache.inherited.clear();
            cache.preview = None;
            cache.patterns = None;
        }
        cache.revision
    }
    pub(crate) fn operation_gestures(
        &mut self,
        key: String,
        rows: impl FnOnce(&RingShortcutSettings) -> Vec<MouseGestureBinding>,
    ) -> (Arc<Vec<MouseGestureBinding>>, Arc<Vec<egui::Id>>) {
        let revision = self.operation_revision();
        let cache = &mut self.operation_view.cache;
        let old = cache.profiles.iter().position(|p| p.0 == key);
        if let Some(i) = old {
            let p = &cache.profiles[i];
            if p.1 == revision {
                return (Arc::clone(&p.2), Arc::clone(&p.3));
            }
        }
        let rows = Arc::new(rows(&self.settings.ring_shortcuts));
        cache.rebuilds[5] += 1;
        let mut previous = old.map(|i| cache.profiles.remove(i));
        let mut used = Vec::new();
        let ids = Arc::new(
            rows.iter()
                .map(|binding| {
                    if let Some((_, _, old, ids)) = &mut previous {
                        if let Some(i) = old
                            .iter()
                            .enumerate()
                            .find(|(i, b)| *b == binding && !used.contains(i))
                            .map(|(i, _)| i)
                        {
                            used.push(i);
                            return ids[i];
                        }
                    }
                    static NEXT: std::sync::atomic::AtomicU64 =
                        std::sync::atomic::AtomicU64::new(1);
                    egui::Id::new((
                        "operation_gesture_identity",
                        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                    ))
                })
                .collect::<Vec<_>>(),
        );
        cache
            .profiles
            .push((key, revision, Arc::clone(&rows), Arc::clone(&ids)));
        (rows, ids)
    }
    pub(crate) fn operation_share_dirty(&self) -> bool {
        self.initial_keymap != self.settings.keymap
            || self.initial_ring_shortcuts != self.settings.ring_shortcuts
            || self.initial_gamepad_enabled != self.settings.gamepad_enabled
            || self.initial_fullscreen_primary_click != self.settings.fullscreen_primary_click
            || matches!(&self.operation_edit,OperationEdit::Keys(k) if k.inputs!=k.original_inputs)
    }
}

pub(crate) enum RowMutation {
    Remove(usize),
    Swap(usize, usize),
    Replace(usize, MouseGestureBinding),
}
impl DraftCache {
    pub fn mutate_rows(&mut self, key: &str, mutation: RowMutation) {
        if let Some((_, _, rows, ids)) = self.profiles.iter_mut().find(|p| p.0 == key) {
            match mutation {
                RowMutation::Remove(i) => {
                    if i < rows.len() {
                        Arc::make_mut(rows).remove(i);
                        Arc::make_mut(ids).remove(i);
                    }
                }
                RowMutation::Swap(a, b) => {
                    if a < rows.len() && b < rows.len() {
                        Arc::make_mut(rows).swap(a, b);
                        Arc::make_mut(ids).swap(a, b);
                    }
                }
                RowMutation::Replace(i, value) => {
                    if let Some(row) = Arc::make_mut(rows).get_mut(i) {
                        *row = value;
                    }
                }
            }
        }
    }
}
