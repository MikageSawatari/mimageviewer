//! Refill list tag badges after a rename commits, without restarting XMP prewarming.

use super::converted_archive_rename::CacheKeyMappings;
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
        let converted = CacheKeyMappings::new(converted_pairs);
        self.refresh_rename_tags_with_mappings(old, new, &converted);
    }

    fn refresh_rename_tags_with_mappings(
        &mut self,
        old: &Path,
        new: &Path,
        converted: &CacheKeyMappings,
    ) {
        let logical_matches = removed_path_key_matcher(&[old.to_path_buf(), new.to_path_buf()]);
        let matches = |key: &str| logical_matches(key) || converted.contains(key);
        self.refresh_tags_matching_for_contexts(&matches);
    }

    pub(crate) fn refresh_tags_matching_for_contexts(&mut self, matches: &impl Fn(&str) -> bool) {
        for id in self.viewer_context_ids() {
            self.with_viewer_context_state(id, |app| {
                app.refresh_rename_tags_matching(matches);
            })
            .unwrap_or_else(|error| panic!("rename tag context {id:?} failed to mount: {error:?}"));
        }
    }

    /// Only the completed mapping's keys are invalidated in the mounted list.
    fn refresh_rename_tags_matching(&mut self, matches: &impl Fn(&str) -> bool) {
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

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::app::tests::phase_c_support::setup_app;
    use crate::grid_item::GridItem;

    #[test]
    fn rename1227_converted_tag_lookup_visits_scale_with_items_across_shared_context_map() {
        let mut env = setup_app();
        let data = env.tmp.path().to_path_buf();
        let app = &mut env.app;
        let new_root = data.join("new0.zip");
        let paths = [
            new_root.clone(),
            PathBuf::from(format!("{}::page.jpg", new_root.display())),
            new_root.join("child.jpg"),
            data.join("new0.zip.bak"),
        ];
        for (index, path) in paths.iter().enumerate() {
            app.tags_db
                .as_mut()
                .unwrap()
                .set_item_tags(
                    &crate::tags_db::item_key_for_path(path),
                    [format!("moved{index}")],
                    crate::tags_db::source::EDIT,
                )
                .unwrap();
        }
        let install = |owner: &mut App| {
            owner.items = paths.iter().cloned().map(GridItem::Image).collect();
            owner.tags_cache.clear();
            for (index, path) in paths.iter().enumerate() {
                owner.set_tags_cache_entry(
                    crate::tags_db::item_key_for_path(path),
                    vec![format!("#cached{index}")],
                );
            }
        };
        app.build_window_context_for_test(122704, install);
        assert_eq!(app.viewer_context_ids().len(), 2);
        for pair_count in [1, 4096] {
            install(app);
            app.with_window_viewer_context_state(122704, install)
                .unwrap();
            let pairs: Vec<_> = (0..pair_count)
                .map(|index| {
                    (
                        data.join(format!("old{index}.zip")),
                        data.join(format!("new{index}.zip")),
                    )
                })
                .collect();
            let converted = CacheKeyMappings::new(&pairs);
            app.refresh_rename_tags_with_mappings(
                &data.join("logical-old.jpg"),
                &data.join("logical-new.jpg"),
                &converted,
            );
            // Each context checks each cached key and each item once against the
            // same map. Increasing the pair count adds no per-item range scans.
            assert_eq!(converted.visits.get(), 2 * 2 * paths.len());
            let assert_values = |owner: &mut App| {
                for (index, path) in paths.iter().enumerate() {
                    let label = if index < 2 { "moved" } else { "cached" };
                    assert_eq!(
                        owner
                            .tags_cache
                            .get(&crate::tags_db::item_key_for_path(path)),
                        Some(&vec![format!("#{label}{index}")]),
                    );
                }
            };
            assert_values(app);
            app.with_window_viewer_context_state(122704, assert_values)
                .unwrap();
            assert_eq!(converted.visits.get(), 2 * 2 * paths.len());
        }
    }
}
