//! Refill list tag badges after a rename commits, without restarting XMP prewarming.

use super::{App, removed_path_key_matcher, tag_item_path};
use std::path::{Path, PathBuf};

impl App {
    /// Completion owns tag adoption independently of the edit UI's deferred rebuild.
    /// Combine logical and converted-cache mappings so each context reads its list once.
    pub(crate) fn refresh_rename_tags_for_contexts(
        &mut self,
        old: &Path,
        new: &Path,
        converted_pairs: &[(PathBuf, PathBuf)],
    ) {
        let mut scopes = vec![old.to_path_buf(), new.to_path_buf()];
        scopes.extend(
            converted_pairs
                .iter()
                .flat_map(|(old, new)| [old.clone(), new.clone()]),
        );
        for id in self.viewer_context_ids() {
            self.with_viewer_context_state(id, |app| {
                app.refresh_tags_cache_after_rename(&scopes);
            })
            .unwrap_or_else(|error| panic!("rename tag context {id:?} failed to mount: {error:?}"));
        }
    }

    /// Only the completed mapping's keys are invalidated in the mounted list.
    pub(crate) fn refresh_tags_cache_after_rename(&mut self, scopes: &[PathBuf]) {
        let matches = removed_path_key_matcher(scopes);
        self.retain_tags_cache(|key| !matches(key));
        let paths: Vec<_> = self
            .items
            .iter()
            .filter_map(tag_item_path)
            .filter(|path| matches(&crate::tags_db::item_key_for_path(path)))
            .map(Path::to_path_buf)
            .collect();
        self.hydrate_tags_cache_for_paths(&paths);
    }
}
