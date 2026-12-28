//! UI ownership of the pre-Shell stale-destination stage (§1.1227).
use super::{App, RenameMigrationInFlight};
use crate::rename_key_migration::{self, StaleDestinationReport, StaleDestinationScope};
use crate::ui_dialogs::rename_item::RenamePhase;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

#[cfg(test)]
mod tests;
mod worker;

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
fn source_covers_destination(source: &Path, destination: &Path) -> bool {
    let source = crate::path_key::normalize(source);
    let destination = crate::path_key::normalize(destination);
    destination == source
        || destination
            .strip_prefix(&source)
            .is_some_and(|tail| tail.starts_with('/') || tail.starts_with("::"))
}
pub(crate) fn origin_path_covers(parent: &str, child: &str) -> bool {
    parent == child
        || child
            .strip_prefix(parent)
            .is_some_and(|tail| tail.starts_with('/') || tail.starts_with("::"))
}

impl App {
    /// Only generic migrations still own origin rows. Read the UI-owned jobs,
    /// never the journal or filesystem, before dispatching folder cleanup.
    pub(crate) fn folder_origin_cleanup_has_pending_source(&self, destination: &Path) -> bool {
        let in_flight = match &self.rename_migration_in_flight {
            Some(RenameMigrationInFlight::Generic { job, .. })
            | Some(RenameMigrationInFlight::Collection { job, .. }) => Some(job),
            None => None,
        };
        let destination = crate::path_key::normalize_keep_drive(destination);
        self.rename_migration_queue
            .iter()
            .chain(self.rename_migration_boot_retry.iter())
            .chain(in_flight)
            .filter(|job| job.generic_pending)
            .flat_map(|job| &job.mappings)
            .any(|mapping| {
                let source = crate::path_key::normalize_keep_drive(&mapping.old_path);
                origin_path_covers(&source, &destination)
                    || origin_path_covers(&destination, &source)
            })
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
        let sidecars_changed = !result.sidecar_pairs.is_empty();
        for (old, parked) in &result.sidecar_pairs {
            let (Some(parent), Some(old_name), Some(new_name)) =
                (old.parent(), old.file_name(), parked.file_name())
            else {
                continue;
            };
            let loaded = self
                .sidecars
                .keys()
                .any(|folder| crate::path_key::eq_keep_drive(folder, parent));
            if !loaded {
                if let Some(index) = result
                    .sidecars
                    .iter()
                    .position(|sidecar| crate::path_key::eq_keep_drive(sidecar.folder(), parent))
                {
                    let sidecar = result.sidecars.swap_remove(index);
                    self.sidecars.insert(parent.to_path_buf(), sidecar);
                }
            }
            let owners: Vec<_> = self
                .sidecars
                .keys()
                .filter(|folder| crate::path_key::eq_keep_drive(folder, parent))
                .cloned()
                .collect();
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
        if result.report.scope != StaleDestinationScope::None {
            let mut removed = vec![destination.to_path_buf()];
            removed.extend(result.report.cache_pairs.iter().map(|(old, _)| old.clone()));
            let include_shared = result.report.scope == StaleDestinationScope::All;
            self.purge_shared_metadata_for_rename_destination(&removed, include_shared);
            self.purge_video_resume_positions_for_rename_destination(&removed, include_shared);
            let roots: Vec<_> = removed
                .iter()
                .map(|path| crate::adjustment_db::normalize_path(path))
                .collect();
            self.invalidate_xmp_rating_reads(|key| {
                roots.iter().any(|root| {
                    key == root
                        || key
                            .strip_prefix(root)
                            .is_some_and(|tail| tail.starts_with("::"))
                })
            });
        }
        if sidecars_changed {
            self.flush_all_sidecars();
        }
    }

    pub(crate) fn rename_retained_sidecar_parents(&self) -> Vec<PathBuf> {
        match self.rename_pending.as_ref().map(|pending| &pending.rx) {
            Some(RenamePhase::Parking(pending)) => pending.parents.clone(),
            Some(RenamePhase::Shell { parents, .. }) => parents.clone(),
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
