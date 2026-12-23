//! Refill list tag badges after a rename commits, without restarting XMP prewarming.

use super::{App, removed_path_key_matcher, tag_item_path};
use std::path::PathBuf;

impl App {
    /// Applies to the currently mounted list. Context adoption calls this for each owner.
    /// A deferred rebuild has no retained mapping and refreshes the whole current list.
    pub(crate) fn refresh_tags_cache_after_rename(&mut self, scopes: Option<&[PathBuf]>) {
        let paths: Vec<PathBuf> = match scopes {
            Some(scopes) => {
                let matches = removed_path_key_matcher(scopes);
                self.retain_tags_cache(|key| !matches(key));
                self.items
                    .iter()
                    .filter_map(tag_item_path)
                    .filter(|path| matches(&crate::tags_db::item_key_for_path(path)))
                    .map(std::path::Path::to_path_buf)
                    .collect()
            }
            None => {
                self.clear_tags_cache();
                self.items
                    .iter()
                    .filter_map(tag_item_path)
                    .map(std::path::Path::to_path_buf)
                    .collect()
            }
        };
        self.hydrate_tags_cache_for_paths(&paths);
    }
}
