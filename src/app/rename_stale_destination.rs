//! UI ownership of the pre-Shell stale-destination stage (§1.1227).
use super::{App, RenameMigrationInFlight};
use crate::rename_key_migration::{
    self, StaleDestinationRange, StaleDestinationReport, StaleDestinationScope,
};
use crate::ui_dialogs::rename_item::RenamePhase;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

#[cfg(test)]
mod tests;
mod worker;
pub(crate) use worker::park_book_destination_at;

pub(crate) struct ParkingPending {
    pub(crate) rx: mpsc::Receiver<ParkingResult>,
    pub(crate) owner: Option<isize>,
    pub(crate) target: PathBuf,
    pub(crate) destination: PathBuf,
    pub(crate) name: String,
    pub(crate) parents: Vec<PathBuf>,
}
pub(crate) struct ParkingResult {
    pub(crate) report: StaleDestinationReport,
    sidecars: Vec<crate::sidecar::SidecarFile>,
    sidecar_pairs: Vec<(PathBuf, PathBuf)>,
}
impl std::fmt::Debug for ParkingResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ParkingResult")
            .field("scope", &self.report.scope)
            .field("rows", &self.report.migration.rows)
            .finish_non_exhaustive()
    }
}
pub(crate) fn cache_root_contains(
    roots: &std::collections::HashSet<String>,
    key: &str,
    file_only: bool,
) -> bool {
    let mut path = key.split("::").next().unwrap_or(key);
    loop {
        if roots.contains(path) {
            return true;
        }
        // The database keeps "/" rows for a single file, so memory keeps them too.
        if file_only {
            return false;
        }
        let Some((parent, _)) = path.rsplit_once('/') else {
            return false;
        };
        path = parent;
    }
}
pub(crate) fn resume_cache_root_contains(
    roots: &std::collections::HashSet<String>,
    key: &crate::book_resume_key::BookResumeKey,
    file_only: bool,
) -> bool {
    match key {
        crate::book_resume_key::BookResumeKey::LegacyPath(key) => {
            cache_root_contains(roots, key, file_only)
        }
        crate::book_resume_key::BookResumeKey::ArchiveLevel { logical_source, .. } => {
            roots.contains(&crate::path_key::normalize_keep_drive(logical_source))
        }
    }
}
pub(crate) fn destination_matcher<'a>(
    destination: Option<&Path>,
    cache_roots: Option<&'a std::collections::HashSet<String>>,
    file_only: bool,
) -> impl Fn(&str) -> bool + 'a {
    let root = destination.map(crate::adjustment_db::normalize_path);
    move |key| {
        root.as_ref().is_some_and(|root| {
            key == root
                || key.strip_prefix(root).is_some_and(|tail| {
                    tail.starts_with("::") || (!file_only && tail.starts_with('/'))
                })
        }) || cache_roots.is_some_and(|roots| cache_root_contains(roots, key, file_only))
    }
}
fn source_covers_destination(source: &Path, destination: &Path) -> bool {
    let source = crate::path_key::normalize(source);
    let destination = crate::path_key::normalize(destination);
    destination == source
        || destination
            .strip_prefix(&source)
            .is_some_and(|tail| tail.starts_with('/') || tail.starts_with("::"))
}
pub(crate) fn origin_path_covers(parent: &str, child: &str) -> bool {
    let parent = parent.trim_end_matches('/');
    let child = child.trim_end_matches('/');
    parent == child
        || child
            .strip_prefix(parent)
            .is_some_and(|tail| tail.starts_with('/') || tail.starts_with("::"))
}

impl App {
    pub(crate) fn stale_destination_memory_has_rows(
        &self,
        destination: &Path,
        range: StaleDestinationRange,
    ) -> bool {
        let root = crate::path_key::normalize_keep_drive(destination);
        let matches = |key: &str| {
            key == root
                || key.strip_prefix(&root).is_some_and(|tail| {
                    tail.starts_with("::") || (!range.file_only() && tail.starts_with('/'))
                })
        };
        self.settings
            .video_resume_positions
            .keys()
            .any(|key| matches(key))
            || self
                .settings
                .video_watched_to_end
                .iter()
                .any(|key| matches(key))
            || self
                .settings
                .video_audio_track_choices
                .keys()
                .any(|key| matches(key))
            || (!range.file_only()
                && self.sidecars.iter().any(|(folder, sidecar)| {
                    sidecar.is_dirty()
                        && origin_path_covers(&root, &crate::path_key::normalize_keep_drive(folder))
                }))
    }

    pub(crate) fn folder_rename_migration_overlaps(&self, destination: &Path) -> bool {
        let overlaps = |path: &Path| {
            source_covers_destination(path, destination)
                || source_covers_destination(destination, path)
        };
        let flight = match &self.rename_migration_in_flight {
            Some(RenameMigrationInFlight::Generic { job, .. })
            | Some(RenameMigrationInFlight::Collection { job, .. }) => Some(job),
            None => None,
        };
        self.rename_migration_queue
            .iter()
            .chain(flight)
            .filter(|job| job.generic_pending)
            .flat_map(|job| &job.mappings)
            .any(|mapping| overlaps(&mapping.old_path) || overlaps(&mapping.new_path))
    }

    pub(crate) fn book_append_blocks_folder_rename(
        &self,
        target: &Path,
        target_is_file: bool,
    ) -> bool {
        if target_is_file {
            return false;
        }
        let Some(crate::books::BookOpIntent::Append {
            target_folder,
            copy_source_books,
            ..
        }) = self.book_op_pending.as_ref().map(|pending| &pending.intent)
        else {
            return false;
        };
        let target = crate::path_key::normalize_keep_drive(target);
        std::iter::once(target_folder)
            .chain(copy_source_books)
            .any(|book| origin_path_covers(&target, &crate::path_key::normalize_keep_drive(book)))
    }

    pub(crate) fn book_append_rename_reflection_pending(&self, root: &Path) -> bool {
        let root = crate::path_key::normalize_keep_drive(root);
        let overlaps = |path: &Path| {
            let path = crate::path_key::normalize_keep_drive(path);
            origin_path_covers(&root, &path) || origin_path_covers(&path, &root)
        };
        if self.rename_pending.as_ref().is_some_and(|pending| {
            overlaps(&pending.source_path) || overlaps(&pending.destination_path)
        }) {
            return true;
        }
        let in_flight = match &self.rename_migration_in_flight {
            Some(RenameMigrationInFlight::Generic { job, .. })
            | Some(RenameMigrationInFlight::Collection { job, .. }) => Some(job),
            None => None,
        };
        self.rename_migration_queue
            .iter()
            .chain(self.rename_migration_boot_retry.iter())
            .chain(in_flight)
            .filter(|job| job.generic_pending)
            .flat_map(|job| &job.mappings)
            .any(|mapping| overlaps(&mapping.old_path) || overlaps(&mapping.new_path))
    }

    pub(crate) fn adopt_stale_destination_parking(
        &mut self,
        destination: &Path,
        mut result: ParkingResult,
    ) {
        // Same-key renames never call this boundary. Clean owners are only
        // reloadable snapshots, including snapshots already queued for flush.
        if result.report.range == StaleDestinationRange::Folder {
            let root = crate::path_key::normalize_keep_drive(destination);
            self.sidecars.retain(|folder, sidecar| {
                !origin_path_covers(&root, &crate::path_key::normalize_keep_drive(folder))
                    || (sidecar.is_dirty() && result.report.scope == StaleDestinationScope::None)
            });
        }
        let sidecars_changed = !result.sidecar_pairs.is_empty();
        let started = std::time::Instant::now();
        let mut owners_by_parent = std::collections::HashMap::<String, Vec<PathBuf>>::new();
        for folder in self.sidecars.keys() {
            owners_by_parent
                .entry(crate::path_key::normalize_keep_drive(folder))
                .or_default()
                .push(folder.clone());
        }
        let mut snapshots = result
            .sidecars
            .drain(..)
            .map(|sidecar| {
                (
                    crate::path_key::normalize_keep_drive(sidecar.folder()),
                    sidecar,
                )
            })
            .collect::<std::collections::HashMap<_, _>>();
        for (old, parked) in &result.sidecar_pairs {
            let (Some(parent), Some(old_name), Some(new_name)) =
                (old.parent(), old.file_name(), parked.file_name())
            else {
                continue;
            };
            let parent_key = crate::path_key::normalize_keep_drive(parent);
            if !owners_by_parent.contains_key(&parent_key) {
                if let Some(sidecar) = snapshots.remove(&parent_key) {
                    self.sidecars.insert(parent.to_path_buf(), sidecar);
                    owners_by_parent.insert(parent_key.clone(), vec![parent.to_path_buf()]);
                }
            }
            let owners = owners_by_parent
                .get(&parent_key)
                .cloned()
                .unwrap_or_default();
            let write_owner = owners.len() == 1;
            if owners.len() > 1 {
                crate::logger::log(format!(
                    "[RENAME-PARK] multiple sidecar owners for {}; renamed memory only, existing dirty state preserved",
                    parent.display()
                ));
            }
            for folder in owners {
                let sidecar = self.sidecars.get_mut(&folder).unwrap();
                sidecar.rename_stale_root(
                    &old_name.to_string_lossy(),
                    &new_name.to_string_lossy(),
                    write_owner,
                );
            }
        }
        self.apply_content_identity_store_mutations(result.report.migration.store_mutations);
        if !result.report.migration.errors.is_empty() {
            for error in &result.report.migration.errors {
                crate::logger::log(format!("[RENAME-PARK] {error}"));
            }
            self.show_feedback_warning("名前変更の準備に一部失敗しました".to_owned());
        }
        if result.report.scope != StaleDestinationScope::None
            && result.report.scope != StaleDestinationScope::OriginsOnly
        {
            let mut removed = vec![destination.to_path_buf()];
            removed.extend(result.report.cache_pairs.iter().map(|(old, _)| old.clone()));
            let include_shared = result.report.scope == StaleDestinationScope::All;
            let cache_roots = result
                .report
                .cache_pairs
                .iter()
                .flat_map(|(old, _)| {
                    [
                        crate::adjustment_db::normalize_path(old),
                        crate::path_key::normalize(old),
                    ]
                })
                .collect::<std::collections::HashSet<_>>();
            let primary = std::slice::from_ref(&removed[0]);
            let file_only = result.report.range.file_only();
            self.purge_shared_metadata_for_rename_scope(
                primary,
                &[],
                include_shared,
                false,
                file_only,
                Some(&cache_roots),
            );
            self.purge_video_resume_positions_for_rename_scope(
                primary,
                include_shared,
                file_only,
                Some(&cache_roots),
            );
            self.book_resume_meters
                .remove_converted_roots(cache_roots.clone(), file_only);
            self.invalidate_xmp_rating_reads(destination_matcher(
                Some(destination),
                Some(&cache_roots),
                file_only,
            ));
        }
        if sidecars_changed {
            self.flush_all_sidecars();
        }
        crate::perf::event(
            "rename",
            "adopt_stale_destination",
            None,
            0,
            &[
                (
                    "elapsed_ms",
                    serde_json::json!(started.elapsed().as_millis()),
                ),
                (
                    "range",
                    serde_json::json!(format!("{:?}", result.report.range)),
                ),
                (
                    "archives",
                    serde_json::json!(result.report.cache_pairs.len()),
                ),
            ],
        );
    }

    pub(crate) fn rename_retained_sidecar_parents(&self) -> Vec<PathBuf> {
        match self.rename_pending.as_ref().map(|pending| &pending.rx) {
            Some(RenamePhase::Parking(pending)) => pending.parents.clone(),
            Some(RenamePhase::Shell { parents, .. }) => parents.clone(),
            Some(RenamePhase::WaitingForMigration { target, .. }) => target
                .parent()
                .map(|parent| vec![parent.to_path_buf()])
                .unwrap_or_default(),
            None => Vec::new(),
        }
    }
    pub(crate) fn retain_rename_sidecars(&mut self) {
        let parents = self.rename_retained_sidecar_parents();
        self.sidecars.retain(|folder, _| {
            parents
                .iter()
                .any(|parent| crate::path_key::eq_keep_drive(folder, parent))
        });
    }
}
