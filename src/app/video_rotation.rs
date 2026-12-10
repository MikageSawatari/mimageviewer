use super::*;

impl App {
    /// The keyed owner is loaded at startup and updated at every accepted edit.
    /// Viewing geometry and source adoption must not synchronously query the DB.
    pub(crate) fn video_user_rotation_for_path(&self, path: &Path) -> crate::rotation_db::Rotation {
        self.rotation_for_page_key(&crate::adjustment_db::normalize_path(path))
    }

    pub(crate) fn video_user_rotation_for_idx(&self, idx: usize) -> crate::rotation_db::Rotation {
        match self.items.get(idx) {
            Some(GridItem::Video(path)) => self.video_user_rotation_for_path(path),
            _ => crate::rotation_db::Rotation::None,
        }
    }

    /// Rotation belongs to a file, while each output supplies its own source epoch.
    /// Use actual player paths: a deferred swap already projects the next list index.
    #[cfg(windows)]
    pub(super) fn sync_video_source_rotations_for_keys(&mut self, keys: &[String]) {
        let rotations: std::collections::HashMap<_, _> = keys
            .iter()
            .map(|key| (key.clone(), self.rotation_for_page_key(key)))
            .collect();
        for id in self.viewer_context_ids() {
            let _ = self.with_viewer_context(id, |app| {
                for (idx, item) in app.items.iter().enumerate() {
                    if let GridItem::Video(path) = item
                        && let Some(&rotation) =
                            rotations.get(&crate::adjustment_db::normalize_path(path))
                    {
                        app.rotation_cache.insert(idx, rotation);
                    }
                }
                let mut reset_zoom = false;
                let mut refresh_dims = Vec::new();
                for (idx, entry) in &app.fs_cache {
                    if let FsCacheEntry::Video { player, .. } = entry
                        && let Some(&rotation) =
                            rotations.get(&crate::adjustment_db::normalize_path(player.path()))
                    {
                        player.set_native_video_zoom_state(None);
                        player.set_native_video_source_rotation(rotation);
                        reset_zoom |= app.fullscreen_idx == Some(*idx);
                        refresh_dims.push(*idx);
                    }
                }
                if let Some(pending) = &app.native_video_source_swap_pending {
                    if let Some(&rotation) =
                        rotations.get(&crate::adjustment_db::normalize_path(&pending.from_path))
                    {
                        pending.native_output.set_video_zoom_state(None);
                        pending.native_output.set_video_source_rotation(
                            pending.native_output.source_epoch(),
                            rotation,
                        );
                        reset_zoom = true;
                    }
                }
                if reset_zoom {
                    app.video_zoom_state = None;
                }
                for idx in refresh_dims {
                    app.record_fs_cache_page_dims_for_spread(idx);
                }
            });
        }
    }
}
