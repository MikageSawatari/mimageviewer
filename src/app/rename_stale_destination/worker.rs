use super::*;
use crate::sidecar::{SidecarFile, SidecarImportLoad};
use eframe::egui;

impl App {
    /// Folder F2 only clears stale page origins; all other metadata keeps its
    /// existing folder-rename behavior. Reuse the pre-Shell worker ownership.
    pub(crate) fn start_folder_origin_cleanup(
        &self,
        ctx: &egui::Context,
        owner: Option<isize>,
        target: PathBuf,
        name: String,
    ) -> Result<ParkingPending, String> {
        let destination = target.with_file_name(&name);
        let skip_cleanup = self.folder_origin_cleanup_has_pending_source(&destination);
        let (tx, rx) = mpsc::channel();
        let worker_target = target.clone();
        let worker_destination = destination.clone();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("rename-folder-origin-cleanup".into())
            .spawn(move || {
                if let Err(error) = crate::book_page_origin::clear_stale_folder_destination(
                    &worker_target,
                    &worker_destination,
                    skip_cleanup,
                ) {
                    crate::logger::log(format!("[RENAME-ORIGIN] {error}"));
                }
                let _ = tx.send(ParkingResult {
                    report: StaleDestinationReport {
                        migration: rename_key_migration::RenameMigrationReport {
                            rows: 0,
                            errors: Vec::new(),
                            converted_cache_pairs: Vec::new(),
                            store_mutations: Default::default(),
                            panicked: false,
                        },
                        scope: StaleDestinationScope::None,
                        parked_path: PathBuf::new(),
                        cache_pairs: Vec::new(),
                    },
                    sidecars: Vec::new(),
                    sidecar_pairs: Vec::new(),
                });
                ctx.request_repaint();
            })
            .map_err(|error| format!("変更先の情報を確認する処理を開始できません: {error}"))?;
        Ok(ParkingPending {
            rx,
            owner,
            target,
            destination,
            name,
            parents: Vec::new(),
        })
    }

    pub(crate) fn start_stale_destination_parking(
        &self,
        ctx: &egui::Context,
        owner: Option<isize>,
        target: PathBuf,
        name: String,
    ) -> Result<ParkingPending, String> {
        let destination = target.with_file_name(&name);
        let data_dir = self.rename_migration_data_dir();
        let timestamp = parking_timestamp();
        let parked = rename_key_migration::stale_destination_parked_path(&destination, &timestamp);
        let pairs = sidecar_probe_pairs(&data_dir, &destination, &parked);
        let backup =
            self.settings.sidecar_backup_enabled || self.settings.tag_sidecar_backup_enabled;
        let mut parents: Vec<PathBuf> = Vec::new();
        let mut unread: Vec<PathBuf> = Vec::new();
        let mut loaded_sidecar_rows = [false; 2];
        if backup {
            for (index, (path, _)) in pairs.iter().enumerate() {
                let Some(parent) = path.parent() else {
                    continue;
                };
                let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                if !parents
                    .iter()
                    .any(|seen| crate::path_key::eq_keep_drive(seen, parent))
                {
                    parents.push(parent.to_path_buf());
                }
                let aliases = self
                    .sidecars
                    .iter()
                    .filter(|(folder, _)| crate::path_key::eq_keep_drive(folder, parent))
                    .map(|(_, sidecar)| sidecar)
                    .collect::<Vec<_>>();
                if aliases.is_empty() {
                    if !unread
                        .iter()
                        .any(|seen| crate::path_key::eq_keep_drive(seen, parent))
                    {
                        unread.push(parent.to_path_buf());
                    }
                } else {
                    loaded_sidecar_rows[index.min(1)] |= aliases
                        .iter()
                        .any(|sidecar| sidecar.has_stale_root(file_name));
                }
            }
        }
        // This snapshot belongs to the UI confirmation, before the worker can
        // change stores. Collection-only jobs no longer own any generic DB rows.
        let in_flight = match &self.rename_migration_in_flight {
            Some(RenameMigrationInFlight::Generic { job, .. })
            | Some(RenameMigrationInFlight::Collection { job, .. }) => Some(job),
            None => None,
        };
        let mut pending_source = false;
        let mut pending_exact = false;
        for job in self
            .rename_migration_queue
            .iter()
            .chain(self.rename_migration_boot_retry.iter())
            .chain(in_flight)
            .filter(|job| job.generic_pending)
        {
            for mapping in &job.mappings {
                pending_source |= source_covers_destination(&mapping.old_path, &destination);
                pending_exact |= crate::path_key::normalize(&mapping.old_path)
                    == crate::path_key::normalize(&destination);
            }
        }
        let destination_key = crate::path_key::normalize_keep_drive(&destination);
        let matches_destination = |key: &str| {
            key == destination_key
                || key
                    .strip_prefix(&destination_key)
                    .is_some_and(|tail| tail.starts_with("::"))
        };
        let media_has_rows = self
            .settings
            .video_resume_positions
            .keys()
            .any(|key| matches_destination(key))
            || self
                .settings
                .video_watched_to_end
                .iter()
                .any(|key| matches_destination(key))
            || self
                .settings
                .video_audio_track_choices
                .keys()
                .any(|key| matches_destination(key));
        let (tx, rx) = mpsc::channel();
        let worker_target = target.clone();
        let worker_destination = destination.clone();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("rename-stale-destination".into())
            .spawn(move || {
                let result = run_parking(
                    &data_dir,
                    &worker_target,
                    &worker_destination,
                    &timestamp,
                    pending_source,
                    pending_exact,
                    backup,
                    loaded_sidecar_rows,
                    unread,
                    media_has_rows,
                );
                let _ = tx.send(result);
                ctx.request_repaint();
            })
            .map_err(|error| format!("変更先の情報を確認する処理を開始できません: {error}"))?;
        Ok(ParkingPending {
            rx,
            owner,
            target,
            destination,
            name,
            parents,
        })
    }
}

fn run_parking(
    data_dir: &Path,
    target: &Path,
    destination: &Path,
    timestamp: &str,
    pending_source: bool,
    pending_exact: bool,
    backup: bool,
    loaded_sidecar_rows: [bool; 2],
    unread: Vec<PathBuf>,
    media_has_rows: bool,
) -> ParkingResult {
    let started = std::time::Instant::now();
    let parked = rename_key_migration::stale_destination_parked_path(destination, timestamp);
    let pairs = sidecar_probe_pairs(data_dir, destination, &parked);
    let mut sidecars = Vec::new();
    let mut errors = Vec::new();
    let safe_destination = !rename_key_migration::same_metadata_key(target, destination)
        && matches!(destination.try_exists(), Ok(false));
    if backup && safe_destination && (!pending_source || pending_exact) {
        for parent in unread {
            let loaded = SidecarFile::load_for_import(&parent);
            match &loaded {
                SidecarImportLoad::Unreadable { error, .. }
                | SidecarImportLoad::Corrupt { error, .. } => errors.push(error.clone()),
                SidecarImportLoad::UnsupportedVersion { version, .. } => errors.push(format!(
                    "{}: unsupported sidecar version {version}",
                    parent.display()
                )),
                SidecarImportLoad::WriterFailed { .. }
                | SidecarImportLoad::ChangedDuringRead { .. } => errors.push(format!(
                    "{}: sidecar could not be read safely",
                    parent.display()
                )),
                SidecarImportLoad::Missing { .. } | SidecarImportLoad::Loaded(_) => {}
            }
            sidecars.push(loaded.into_sidecar());
        }
    }
    let mut sidecar_rows = [false; 2];
    if backup {
        sidecar_rows = loaded_sidecar_rows;
        for (index, (path, _)) in pairs.iter().enumerate() {
            sidecar_rows[index.min(1)] |= sidecars.iter().any(|sidecar| {
                path.parent()
                    .is_some_and(|parent| crate::path_key::eq_keep_drive(parent, sidecar.folder()))
                    && path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| sidecar.has_stale_root(name))
            });
        }
    }
    let mut report = rename_key_migration::park_stale_destination_at(
        data_dir,
        target,
        destination,
        timestamp,
        pending_source,
        sidecar_rows[0],
        sidecar_rows[1],
        media_has_rows,
    );
    // A queued exact source owns its DB rows but its old backup must still be
    // parked. Other skip reasons must leave both DB and backups untouched.
    let valid_parked_name = parked
        .file_name()
        .is_some_and(|name| name.to_string_lossy().encode_utf16().count() <= 255);
    let pending_backup = if backup
        && pending_exact
        && safe_destination
        && sidecar_rows.iter().any(|rows| *rows)
        && valid_parked_name
    {
        match pending_sidecar_destination_is_free(destination) {
            Ok(free) => free,
            Err(error) => {
                report.migration.errors.push(error.to_string());
                false
            }
        }
    } else {
        false
    };
    let sidecar_pairs = if backup && (report.scope != StaleDestinationScope::None || pending_backup)
    {
        pairs
            .into_iter()
            .enumerate()
            .filter_map(|(index, pair)| {
                (index == 0
                    || report.cache_pairs.contains(&pair)
                    || (pending_backup && sidecar_rows[1]))
                    .then_some(pair)
            })
            .collect()
    } else {
        Vec::new()
    };
    report.migration.errors.extend(errors);
    crate::perf::event(
        "rename",
        "park_stale_destination",
        None,
        0,
        &[
            (
                "elapsed_ms",
                serde_json::json!(started.elapsed().as_millis()),
            ),
            ("rows", serde_json::json!(report.migration.rows)),
            ("errors", serde_json::json!(report.migration.errors.len())),
        ],
    );
    ParkingResult {
        report,
        sidecars,
        sidecar_pairs,
    }
}

fn sidecar_probe_pairs(
    data_dir: &Path,
    destination: &Path,
    parked: &Path,
) -> Vec<(PathBuf, PathBuf)> {
    let mut pairs = vec![(destination.to_path_buf(), parked.to_path_buf())];
    pairs.extend(rename_key_migration::converted_archive_cache_pairs(
        data_dir,
        destination,
        parked,
        false,
        &[],
    ));
    pairs
}

fn pending_sidecar_destination_is_free(destination: &Path) -> std::io::Result<bool> {
    let parent = destination
        .parent()
        .ok_or_else(|| std::io::Error::other("no parent"))?;
    for entry in std::fs::read_dir(parent)? {
        if rename_key_migration::same_metadata_key(&entry?.path(), destination) {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(windows)]
fn parking_timestamp() -> String {
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rename1227_worker_distinguishes_original_and_predicted_cache_sidecar_rows() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("books");
        let data = dir.path().join("data");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        let target = folder.join("a.zip");
        let destination = folder.join("b.zip");
        let mut source = SidecarFile::new(folder.clone());
        source.set_tags("b.zip", ["source"]);
        assert!(source.flush_blocking());
        let original_only = run_parking(
            &data,
            &target,
            &destination,
            "20261223-213045",
            false,
            false,
            true,
            [false; 2],
            vec![folder.clone()],
            false,
        );
        assert_eq!(original_only.report.scope, StaleDestinationScope::All);
        assert!(original_only.report.cache_pairs.is_empty());
        assert_eq!(original_only.sidecar_pairs.len(), 1);

        let cache = crate::archive_cache::cache_zip_path_for_data_dir(&data, &destination);
        let cache_parent = cache.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&cache_parent).unwrap();
        let cache_name = cache.file_name().unwrap().to_string_lossy().to_lowercase();
        let mut cached = SidecarFile::new(cache_parent.clone());
        cached.set_adjust(
            &format!("{cache_name}::001.jpg"),
            crate::adjustment::AdjustParams {
                brightness: 31.0,
                ..Default::default()
            },
        );
        assert!(cached.flush_blocking());
        let sidecar_path = cache_parent.join(crate::sidecar::SIDECAR_FILENAME);
        let bytes = std::fs::read(&sidecar_path).unwrap();
        let with_cache = run_parking(
            &data,
            &target,
            &destination,
            "20261223-213045",
            false,
            false,
            true,
            [false; 2],
            vec![folder, cache_parent],
            false,
        );
        assert_eq!(with_cache.report.scope, StaleDestinationScope::All);
        assert_eq!(with_cache.report.cache_pairs.len(), 1);
        assert_eq!(with_cache.sidecar_pairs.len(), 2);
        assert_eq!(std::fs::read(&sidecar_path).unwrap(), bytes);
        assert_eq!(
            with_cache
                .sidecars
                .iter()
                .find_map(|sidecar| sidecar.items().get(&format!("{cache_name}::001.jpg")))
                .unwrap()
                .adjust
                .as_ref()
                .unwrap()
                .brightness,
            31.0
        );
    }

    #[test]
    fn rename1227_parking_worker_reads_sidecar_only_rows_without_writing_them() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("books");
        let data = dir.path().join("data");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        let mut sidecar = SidecarFile::new(folder.clone());
        sidecar.set_adjust(
            "b.jpg",
            crate::adjustment::AdjustParams {
                brightness: 19.0,
                ..Default::default()
            },
        );
        assert!(sidecar.flush_blocking());
        let file = folder.join(crate::sidecar::SIDECAR_FILENAME);
        let bytes = std::fs::read(&file).unwrap();
        let target = folder.join("a.jpg");
        let destination = folder.join("b.jpg");
        let result = run_parking(
            &data,
            &target,
            &destination,
            "20261223-213045",
            false,
            false,
            true,
            [false; 2],
            vec![folder.clone()],
            false,
        );
        assert_eq!(result.report.scope, StaleDestinationScope::All);
        assert_eq!(result.sidecar_pairs[0].0, destination);
        assert_eq!(
            result.sidecars[0].items()["b.jpg"]
                .adjust
                .as_ref()
                .unwrap()
                .brightness,
            19.0
        );
        assert_eq!(std::fs::read(&file).unwrap(), bytes);

        let off = run_parking(
            &data,
            &target,
            &destination,
            "20261223-213045",
            false,
            false,
            false,
            [false; 2],
            vec![folder.clone()],
            false,
        );
        assert_eq!(off.report.scope, StaleDestinationScope::None);
        assert!(off.sidecars.is_empty());
        assert!(off.sidecar_pairs.is_empty());
        assert_eq!(std::fs::read(&file).unwrap(), bytes);

        let queued = run_parking(
            &data,
            &target,
            &destination,
            "20261223-213045",
            true,
            true,
            true,
            [false; 2],
            vec![folder.clone()],
            false,
        );
        assert_eq!(queued.report.scope, StaleDestinationScope::None);
        assert_eq!(queued.sidecar_pairs[0].0, destination);
        assert_eq!(std::fs::read(&file).unwrap(), bytes);

        let ancestor = run_parking(
            &data,
            &target,
            &destination,
            "20261223-213045",
            true,
            false,
            true,
            [false; 2],
            vec![folder.clone()],
            false,
        );
        assert!(ancestor.sidecars.is_empty());
        assert!(ancestor.sidecar_pairs.is_empty());
        assert_eq!(std::fs::read(&file).unwrap(), bytes);

        let same_key = run_parking(
            &data,
            &destination,
            &destination,
            "20261223-213045",
            true,
            true,
            true,
            [true, false],
            vec![folder.clone()],
            false,
        );
        assert!(same_key.sidecars.is_empty());
        assert!(same_key.sidecar_pairs.is_empty());
        std::fs::write(folder.join("B.JPG"), b"existing owner").unwrap();
        let existing = run_parking(
            &data,
            &target,
            &destination,
            "20261223-213045",
            true,
            true,
            true,
            [true, false],
            vec![folder],
            false,
        );
        assert!(existing.sidecar_pairs.is_empty());
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
    }
}

#[cfg(not(windows))]
fn parking_timestamp() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut days = seconds / 86400;
    let mut year = 1970u64;
    let leap = |year: u64| year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    loop {
        let count = if leap(year) { 366 } else { 365 };
        if days < count {
            break;
        }
        days -= count;
        year += 1;
    }
    let mut month = 1;
    for count in [
        31,
        if leap(year) { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ] {
        if days < count {
            break;
        }
        days -= count;
        month += 1;
    }
    format!(
        "{year:04}{month:02}{:02}-{:02}{:02}{:02}",
        days + 1,
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}
