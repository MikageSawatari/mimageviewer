use super::*;
use crate::sidecar::{SidecarFile, SidecarImportLoad};
use eframe::egui;

impl App {
    #[cfg(test)]
    pub(crate) fn start_stale_destination_parking(
        &self,
        ctx: &egui::Context,
        owner: Option<isize>,
        target: PathBuf,
        name: String,
    ) -> Result<ParkingPending, String> {
        self.start_stale_destination_parking_in_range(
            ctx,
            owner,
            target,
            name,
            StaleDestinationRange::File,
        )
    }

    pub(crate) fn start_stale_destination_parking_in_range(
        &self,
        ctx: &egui::Context,
        owner: Option<isize>,
        target: PathBuf,
        name: String,
        range: StaleDestinationRange,
    ) -> Result<ParkingPending, String> {
        let destination = target.with_file_name(&name);
        let data_dir = self.rename_migration_data_dir();
        let timestamp = parking_timestamp();
        let parked = rename_key_migration::stale_destination_parked_path_in_range(
            &destination,
            &timestamp,
            range,
        );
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
        let media_has_rows = self.stale_destination_memory_has_rows(&destination, range);
        let mut loaded_names = std::collections::HashMap::<String, Vec<String>>::new();
        if backup && !range.file_only() {
            let cache_prefix = format!(
                "{}/",
                crate::path_key::normalize_keep_drive(&data_dir.join("archive_cache"))
            );
            for (parent, sidecar) in &self.sidecars {
                let key = crate::path_key::normalize_keep_drive(parent);
                if key.starts_with(&cache_prefix) {
                    let roots = loaded_names.entry(key).or_default();
                    roots.extend(
                        sidecar
                            .items()
                            .keys()
                            .map(|name| name.split("::").next().unwrap_or(name).to_owned()),
                    );
                    roots.sort();
                    roots.dedup();
                }
            }
        }
        if !range.file_only() {
            pending_source = false;
            pending_exact = false;
            if self
                .rename_migration_boot_retry
                .iter()
                .filter(|job| job.generic_pending)
                .flat_map(|job| &job.mappings)
                .any(|mapping| {
                    source_covers_destination(&mapping.old_path, &destination)
                        || source_covers_destination(&destination, &mapping.old_path)
                        || source_covers_destination(&mapping.new_path, &destination)
                        || source_covers_destination(&destination, &mapping.new_path)
                })
            {
                crate::logger::log(
                    "[RENAME-PARK] overlapping boot-retry migration; continuing without waiting",
                );
            }
        }
        let (tx, rx) = mpsc::channel();
        let worker_target = target.clone();
        let worker_destination = destination.clone();
        let ctx = ctx.clone();
        let activity = self.idle_file_activity();
        #[cfg(test)]
        let test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::capture();
        std::thread::Builder::new()
            .name("rename-stale-destination".into())
            .spawn(move || {
                let _activity = activity;
                #[cfg(test)]
                let _test_epoch_scope =
                    test_epoch_scope.map(crate::page_edit_write_epoch::TestEpochScope::enter);
                let result = run_parking_in_range(
                    &data_dir,
                    &worker_target,
                    &worker_destination,
                    &timestamp,
                    range,
                    loaded_names,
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

#[cfg(test)]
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
    run_parking_in_range(
        data_dir,
        target,
        destination,
        timestamp,
        StaleDestinationRange::File,
        Default::default(),
        pending_source,
        pending_exact,
        backup,
        loaded_sidecar_rows,
        unread,
        media_has_rows,
    )
}

fn run_parking_in_range(
    data_dir: &Path,
    target: &Path,
    destination: &Path,
    timestamp: &str,
    range: StaleDestinationRange,
    loaded_names: std::collections::HashMap<String, Vec<String>>,
    pending_source: bool,
    pending_exact: bool,
    backup: bool,
    loaded_sidecar_rows: [bool; 2],
    unread: Vec<PathBuf>,
    media_has_rows: bool,
) -> ParkingResult {
    let started = std::time::Instant::now();
    let parked =
        rename_key_migration::stale_destination_parked_path_in_range(destination, timestamp, range);
    let mut pairs = sidecar_probe_pairs(data_dir, destination, &parked);
    let mut unread = unread;
    let mut unread_parents = unread
        .iter()
        .map(|parent| crate::path_key::normalize_keep_drive(parent))
        .collect::<std::collections::HashSet<_>>();
    let mut prepared_cache_pairs = None;
    if !range.file_only() {
        if let Ok(cache_pairs) =
            rename_key_migration::stale_folder_cache_pairs(data_dir, destination, &parked, false)
        {
            prepared_cache_pairs = Some(cache_pairs.clone());
            pairs.truncate(1);
            for (old, new) in cache_pairs {
                let marked = if old.file_name() == new.file_name() {
                    rename_key_migration::stale_destination_parked_path(&old, timestamp)
                } else {
                    new
                };
                if let Some(parent) = old.parent() {
                    if unread_parents.insert(crate::path_key::normalize_keep_drive(parent)) {
                        unread.push(parent.to_path_buf());
                    }
                }
                pairs.push((old, marked));
            }
        }
    }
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
    let sidecars_by_parent = sidecars
        .iter()
        .map(|sidecar| {
            (
                crate::path_key::normalize_keep_drive(sidecar.folder()),
                sidecar,
            )
        })
        .collect::<std::collections::HashMap<_, _>>();
    let mut sidecar_rows = [false; 2];
    if backup {
        sidecar_rows = loaded_sidecar_rows;
        for (index, (path, _)) in pairs.iter().enumerate() {
            sidecar_rows[index.min(1)] |= path
                .parent()
                .and_then(|parent| loaded_names.get(&crate::path_key::normalize_keep_drive(parent)))
                .is_some_and(|names| {
                    path.file_name().is_some_and(|name| {
                        let root = name.to_string_lossy().to_lowercase();
                        names.iter().any(|name| {
                            name == &root
                                || name
                                    .strip_prefix(&root)
                                    .is_some_and(|tail| tail.starts_with("::"))
                        })
                    })
                });
            sidecar_rows[index.min(1)] |= path
                .parent()
                .and_then(|parent| {
                    sidecars_by_parent.get(&crate::path_key::normalize_keep_drive(parent))
                })
                .is_some_and(|sidecar| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| sidecar.has_stale_root(name))
                });
        }
    }
    drop(sidecars_by_parent);
    let mut report = rename_key_migration::park_stale_destination_in_range_at(
        data_dir,
        target,
        destination,
        timestamp,
        range,
        prepared_cache_pairs,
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
    let parked_cache_roots = report
        .cache_pairs
        .iter()
        .map(|(old, _)| old.clone())
        .collect::<std::collections::HashSet<_>>();
    let sidecar_pairs = if backup
        && ((report.scope != StaleDestinationScope::None
            && report.scope != StaleDestinationScope::OriginsOnly)
            || pending_backup)
    {
        pairs
            .into_iter()
            .enumerate()
            .filter_map(|(index, pair)| {
                (index == 0
                    || parked_cache_roots.contains(&pair.0)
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
            ("range", serde_json::json!(format!("{range:?}"))),
            ("archives", serde_json::json!(report.cache_pairs.len())),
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

pub(crate) fn park_book_destination_at(
    data: &Path,
    target: &Path,
    destination: &Path,
    backup: bool,
    loaded_names: std::collections::HashMap<String, Vec<String>>,
    memory_has_rows: bool,
) -> ParkingResult {
    let loaded_parent = destination
        .parent()
        .and_then(|parent| loaded_names.get(&crate::path_key::normalize_keep_drive(parent)))
        .is_some_and(|names| {
            destination.file_name().is_some_and(|name| {
                names.iter().any(|entry| {
                    let root = name.to_string_lossy().to_lowercase();
                    entry == &root
                        || entry
                            .strip_prefix(&root)
                            .is_some_and(|tail| tail.starts_with("::"))
                })
            })
        });
    run_parking_in_range(
        data,
        target,
        destination,
        &parking_timestamp(),
        StaleDestinationRange::Folder,
        loaded_names,
        false,
        false,
        backup,
        [loaded_parent, false],
        target
            .parent()
            .map(|p| vec![p.to_path_buf()])
            .unwrap_or_default(),
        memory_has_rows,
    )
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
    fn folder1246_converted_sidecar_same_basename_is_parked_and_reimport_never_edits_new_archive() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        for loaded in [false, true] {
            let mut env = crate::app::tests::phase_c_support::setup_app();
            let data = env.tmp.path().to_path_buf();
            let parent = data.join("books");
            std::fs::create_dir(&parent).unwrap();
            let a = parent.join("A");
            let b = parent.join("B");
            let source = a.join("child/book.rar");
            let ledger = crate::content_identity::open_ledger_connection_at(
                &data.join("content_identity.db"),
            )
            .unwrap();
            ledger.execute("INSERT INTO edit_origin(file_key,size,head_hash,hashed_mtime,kind,last_edit_at) VALUES (?1,0,'',0,'convertible',0)",[crate::path_key::normalize_keep_drive(&source)]).unwrap();
            drop(ledger);
            let cache = crate::archive_cache::cache_zip_path_for_data_dir(&data, &source);
            let cache_parent = cache.parent().unwrap().to_path_buf();
            std::fs::create_dir_all(&cache_parent).unwrap();
            let name = cache.file_name().unwrap().to_string_lossy().to_lowercase();
            let rel = format!("{name}::p.jpg");
            let mut sidecar = SidecarFile::new(cache_parent.clone());
            sidecar.set_adjust(
                &rel,
                crate::adjustment::AdjustParams {
                    brightness: 19.0,
                    ..Default::default()
                },
            );
            assert!(sidecar.flush_blocking());
            let mut names = std::collections::HashMap::new();
            if loaded {
                sidecar.set_adjust(
                    &rel,
                    crate::adjustment::AdjustParams {
                        brightness: 41.0,
                        ..Default::default()
                    },
                );
                env.sidecars.insert(cache_parent.clone(), sidecar);
                names.insert(
                    crate::path_key::normalize_keep_drive(&cache_parent),
                    vec![name.clone()],
                );
            }
            let path = cache_parent.join(crate::sidecar::SIDECAR_FILENAME);
            let before = std::fs::read(&path).unwrap();
            let parking = run_parking_in_range(
                &data,
                &b,
                &a,
                "20261228-213045",
                StaleDestinationRange::Folder,
                names,
                false,
                false,
                true,
                [false; 2],
                vec![parent],
                false,
            );
            assert!(
                parking.report.migration.errors.is_empty(),
                "{:?}",
                parking.report.migration.errors
            );
            assert_eq!(parking.report.cache_pairs.len(), 1);
            assert_eq!(
                std::fs::read(&path).unwrap(),
                before,
                "worker must not write sidecar"
            );
            assert!(
                parking
                    .sidecar_pairs
                    .iter()
                    .any(|(old, new)| old == &cache && old.file_name() != new.file_name())
            );
            env.adopt_stale_destination_parking(&a, parking);
            crate::sidecar::wait_for_pending_writes();
            let crate::sidecar::SidecarImportLoad::Loaded(import) =
                SidecarFile::load_for_import(&cache_parent)
            else {
                panic!("parked sidecar")
            };
            let cancel = std::sync::atomic::AtomicBool::new(false);
            let prepared = crate::sidecar_import::prepare(
                import,
                crate::sidecar_import::ImportFamilies::ALL,
                &cancel,
            )
            .unwrap();
            let completion = crate::sidecar_import::commit(&data, prepared, &cancel);
            assert!(matches!(
                completion,
                crate::sidecar_import::SidecarImportCompletion::Current { .. }
            ));
            let new_page = crate::adjustment_db::normalize_path(&PathBuf::from(format!(
                "{}::p.jpg",
                cache.display()
            )));
            assert!(
                env.adjustment_db
                    .as_ref()
                    .unwrap()
                    .get_page_params(&new_page)
                    .is_none()
            );
            let reloaded = SidecarFile::load(&cache_parent);
            assert!(!reloaded.has_stale_root(&name));
            let marked = reloaded
                .items()
                .iter()
                .find(|(key, _)| key.contains(" (前の項目 "))
                .unwrap()
                .1;
            assert_eq!(
                marked.adjust.as_ref().unwrap().brightness,
                if loaded { 41.0 } else { 19.0 }
            );
        }
    }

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
