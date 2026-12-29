//! Thumbnail-specific settings, catalog checks and creation.
use super::db::{IdlePrepareDb, ItemStamp};
use super::decision::{Failure, Kind};
use super::list::Row;
use super::owner::CreateOutcome;
use super::review::{Backend, Candidate, Creation, Read, RequestRecheck, source_root_missing};
use crate::catalog::CatalogWork;
use crate::io_semaphore::{GlobalIoSemaphore, IoPriority};
use crate::metadata_ownership::{contains, root_key};
use crate::path_key::ExistingPathCasingCache;
use crate::settings::{IdlePrepareRange, Settings};
use crate::thumb_loader::{CacheThumbnailError, decode_cache_thumbnail, save_cache_thumbnail};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub id: Uuid,
    pub root: PathBuf,
    pub(super) key: String,
    pub range: IdlePrepareRange,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SettingsSnapshot {
    pub targets: Vec<Target>,
    pub thumb_px: u32,
    pub thumb_quality: u8,
    pub books_root: PathBuf,
    pub quiet: Duration,
    pub min_free_bytes: u64,
}

impl SettingsSnapshot {
    /// The caller supplies the resolved default books root, since resolving the
    /// Windows Pictures location is not a pure settings operation.
    pub(crate) fn from_settings(settings: &Settings, default_books_root: &Path) -> Self {
        Self::with_enabled(settings, default_books_root, &[])
    }

    pub(crate) fn with_enabled(
        settings: &Settings,
        default_books_root: &Path,
        enabled: &[Uuid],
    ) -> Self {
        let mut targets = settings
            .favorites
            .iter()
            .filter(|f| f.auto_index_thumbs || enabled.contains(&f.id))
            .map(|f| Target {
                id: f.id,
                root: f.path.clone(),
                key: root_key(&f.path),
                range: f.idle_prepare_range,
            })
            .collect::<Vec<_>>();
        targets.sort_by(|a, b| b.key.len().cmp(&a.key.len()).then(a.id.cmp(&b.id)));
        Self {
            targets,
            thumb_px: settings.thumb_px,
            thumb_quality: settings.thumb_quality,
            books_root: settings
                .book_root
                .clone()
                .unwrap_or_else(|| default_books_root.to_path_buf()),
            quiet: Duration::from_secs(u64::from(settings.idle_prepare_quiet_minutes) * 60),
            min_free_bytes: u64::from(settings.idle_prepare_min_free_gb) * 1024 * 1024 * 1024,
        }
    }

    pub(super) fn counts_signature(targets: &[Target]) -> String {
        serde_json::to_string(
            &targets
                .iter()
                .map(|target| (target.id, &target.key, target.range.days()))
                .collect::<Vec<_>>(),
        )
        .expect("target keys and day counts are serializable")
    }

    pub(crate) fn covers(&self, folder: &Path) -> bool {
        let folder = root_key(folder);
        self.targets.iter().any(|t| contains(&t.key, &folder))
    }

    pub(super) fn target(&self, row: &Row, at_ms: i64) -> Option<&Target> {
        // A narrower enabled favorite owns its images even when they are too
        // old for its range. Do not fall back to the outer favorite's range.
        super::review::target_for(&self.targets, row, at_ms)
    }
}

pub(super) fn cutoff(at_ms: i64, range: IdlePrepareRange) -> i64 {
    if range == IdlePrepareRange::All {
        i64::MIN
    } else {
        at_ms / 1000 - range.days() * 86_400
    }
}

#[derive(Clone)]
pub(crate) struct SharedSettings(Arc<Mutex<Arc<SettingsSnapshot>>>);
impl SharedSettings {
    pub(crate) fn new(snapshot: SettingsSnapshot) -> Self {
        Self(Arc::new(Mutex::new(Arc::new(snapshot))))
    }
    pub(crate) fn replace(&self, snapshot: SettingsSnapshot) {
        *self.0.lock().unwrap() = Arc::new(snapshot);
    }
    pub(crate) fn latest(&self) -> Arc<SettingsSnapshot> {
        self.0.lock().unwrap().clone()
    }
}

#[cfg(test)]
pub(super) type PathHook = Box<dyn FnMut(&Path) + Send>;
#[cfg(test)]
pub(super) type SaveHook =
    Box<dyn FnMut(&Path, &crate::catalog::CatalogDb) -> Result<(), CacheThumbnailError> + Send>;

pub(super) struct Thumbnails {
    pub(super) cache_dir: PathBuf,
    pub(super) request_recheck: RequestRecheck,
    io: Arc<GlobalIoSemaphore>,
    pub(super) raw: Arc<crate::raw::RawDevelopExecutor>,
    pub(super) bad_catalogs: BTreeSet<String>,
    pub(super) bad_catalogs_reported: bool,
    pub(super) stopping: Arc<std::sync::atomic::AtomicBool>,
    #[cfg(test)]
    pub(super) decode_hook: Option<PathHook>,
    #[cfg(test)]
    pub(super) metadata_hook: Option<PathHook>,
    #[cfg(test)]
    pub(super) save_hook: Option<SaveHook>,
    #[cfg(test)]
    pub(super) catalog_opens: usize,
    #[cfg(test)]
    pub(super) source_reads: usize,
}

impl Thumbnails {
    pub(super) fn new(
        cache_dir: PathBuf,
        request_recheck: RequestRecheck,
        io: Arc<GlobalIoSemaphore>,
        raw: Arc<crate::raw::RawDevelopExecutor>,
    ) -> Self {
        Self {
            cache_dir,
            request_recheck,
            io,
            raw,
            bad_catalogs: BTreeSet::new(),
            bad_catalogs_reported: false,
            stopping: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            #[cfg(test)]
            decode_hook: None,
            #[cfg(test)]
            metadata_hook: None,
            #[cfg(test)]
            save_hook: None,
            #[cfg(test)]
            catalog_opens: 0,
            #[cfg(test)]
            source_reads: 0,
        }
    }
    /// One damaged catalog excludes its folder from this review only. The
    /// product never rebuilds a catalog, so stopping here would stop every run.
    fn bad_catalog(&mut self, folder: &Path, error: &rusqlite::Error) {
        if self.bad_catalogs.insert(root_key(folder)) && self.bad_catalogs.len() == 1 {
            crate::logger::log(format!(
                "idle_prepare: skipping unreadable catalog {folder:?}: {error}"
            ));
        }
    }

    fn catalog_failed(&self, folder: &Path) -> bool {
        !self.bad_catalogs.is_empty() && self.bad_catalogs.contains(&root_key(folder))
    }

    fn log_bad_catalogs(&mut self) {
        if !self.bad_catalogs_reported && !self.bad_catalogs.is_empty() {
            crate::logger::log(format!(
                "idle_prepare: skipped catalogs: {}",
                self.bad_catalogs.len()
            ));
            self.bad_catalogs_reported = true;
        }
    }

    /// No source-path stat/read/casing restoration in a review. An old catalog
    /// is opened read-only and only signatures (not image blobs) are selected.
    fn catalog_stamps(&mut self, rows: &[Row]) -> Read<Stamps> {
        let source = rows[0].source_path();
        let folder = source.parent().expect("inventory file has a parent");
        if self.catalog_failed(folder) {
            return Read::Bad;
        }
        let work = CatalogWork::capture(&self.cache_dir);
        let all_names = rows.iter().any(|row| row.real_name.is_none());
        let names = rows
            .iter()
            .filter_map(|row| row.real_name.as_deref())
            .collect::<Vec<_>>();
        #[cfg(test)]
        {
            self.catalog_opens += 1;
        }
        let result = work.open_existing(folder).and_then(|db| match db {
            Some(db) => db.thumbnail_stamps(&names, all_names),
            None => Ok(HashMap::new()),
        });
        match result {
            Ok(stamps) => Read::Ready(Stamps::new(stamps, all_names)),
            Err(_) if !work.is_admitted() => Read::Cancelled,
            Err(e) => {
                self.bad_catalog(folder, &e);
                Read::Bad
            }
        }
    }

    pub(super) fn metadata_stamp(path: &Path) -> std::io::Result<(ItemStamp, i64)> {
        let metadata = std::fs::metadata(path)?;
        if !metadata.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "not an image file",
            ));
        }
        let time = metadata.modified()?;
        let body_mtime_ms = match time.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_millis() as i64,
            Err(e) => -(e.duration().as_millis() as i64),
        };
        let size = i64::try_from(metadata.len()).map_err(std::io::Error::other)?;
        Ok((
            ItemStamp {
                item_key: root_key(path),
                body_mtime_ms,
                body_size: size,
            },
            crate::ui_helpers::mtime_secs(&metadata),
        ))
    }

    fn create_one(
        &mut self,
        candidate: &Candidate<crate::catalog::CatalogAdmission>,
        target: Option<&Target>,
        settings: &SharedSettings,
        db: &mut IdlePrepareDb,
    ) -> Result<Creation, Failure> {
        use std::sync::atomic::Ordering;
        if self.stopping.load(Ordering::Acquire) {
            return Ok(Creation::Outcome(CreateOutcome::Cancelled));
        }
        if self.catalog_failed(candidate.row.folder()) {
            return Ok(Creation::Outcome(CreateOutcome::Cancelled));
        }
        let work = CatalogWork::with_admission(&self.cache_dir, candidate.admission);
        if !work.is_admitted() {
            return Ok(Creation::Outcome(CreateOutcome::Cancelled));
        }
        let io = self.io.clone();
        let _permit = io.acquire(IoPriority::Low);
        if self.stopping.load(Ordering::Acquire) || !work.is_admitted() {
            return Ok(Creation::Outcome(CreateOutcome::Cancelled));
        }
        #[cfg(test)]
        {
            self.source_reads += 1;
        }
        let recorded = candidate.row.source_path();
        let restored = ExistingPathCasingCache::default().restore(&recorded);
        // A migrated row has only its comparison key. When that key cannot be
        // resolved, its absence says nothing about the image's real spelling.
        let spelling_known = restored.is_some()
            || (candidate.row.real_folder.is_some() && candidate.row.real_name.is_some());
        let path = restored.unwrap_or(recorded);
        #[cfg(test)]
        {
            self.source_reads += 1;
            if let Some(hook) = &mut self.metadata_hook {
                hook(&path);
            }
        }
        let metadata = Self::metadata_stamp(&path);
        if self.stopping.load(Ordering::Acquire) || !work.is_admitted() {
            return Ok(Creation::Outcome(CreateOutcome::Cancelled));
        }
        let (stamp, mtime) = match metadata {
            Ok(stamp) => stamp,
            Err(error) => {
                if super::review::missing_path(&error) {
                    if spelling_known {
                        (self.request_recheck)(path.clone());
                    }
                    if let Some(target) = target {
                        #[cfg(test)]
                        {
                            self.source_reads += 1;
                        }
                        if source_root_missing(&target.root) {
                            return Ok(Creation::MissingDrive(target.root.clone()));
                        }
                    }
                } else {
                    crate::logger::log(format!("idle_prepare: image metadata {path:?}: {error}"));
                }
                return Ok(Creation::Outcome(CreateOutcome::Cancelled));
            }
        };
        let name = path.file_name().and_then(|name| name.to_str());
        if candidate.row.body_stamp() != Some((stamp.body_mtime_ms, stamp.body_size))
            || candidate.row.real_name.as_deref() != name
        {
            (self.request_recheck)(path.clone());
        }
        let Some(folder) = path.parent() else {
            return Ok(Creation::Outcome(CreateOutcome::Cancelled));
        };
        let result = work.open_existing(folder).and_then(|db| match (db, name) {
            (Some(db), Some(name)) => db.thumbnail_stamp(name),
            _ => Ok(None),
        });
        if !work.is_admitted() {
            return Ok(Creation::Outcome(CreateOutcome::Cancelled));
        }
        let cached = match result {
            Ok(stamp) => stamp,
            Err(_) if !work.is_admitted() => {
                return Ok(Creation::Outcome(CreateOutcome::Cancelled));
            }
            Err(e) => {
                self.bad_catalog(folder, &e);
                return Ok(Creation::Outcome(CreateOutcome::Cancelled));
            }
        };
        if cached == Some((mtime, stamp.body_size)) {
            return Ok(Creation::Outcome(CreateOutcome::AlreadyExists));
        }
        if db.is_skipped(Kind::Thumbnail, &stamp)? {
            return Ok(Creation::Outcome(CreateOutcome::Cancelled));
        }
        let catalog = match work.open(folder) {
            Ok(catalog) => catalog,
            Err(_) if !work.is_admitted() => {
                return Ok(Creation::Outcome(CreateOutcome::Cancelled));
            }
            Err(error) if crate::file_list_db::sqlite_corrupt(&error) => {
                self.bad_catalog(folder, &error);
                return Ok(Creation::Outcome(CreateOutcome::Cancelled));
            }
            Err(error) => return Err(Failure::Work(error.to_string())),
        };
        if self.stopping.load(Ordering::Acquire) || !work.is_admitted() || catalog.is_retired() {
            return Ok(Creation::Outcome(CreateOutcome::Cancelled));
        }
        let current = settings.latest();
        let result = db.with_read_marker(Kind::Thumbnail, &stamp, || {
            let decoded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                #[cfg(test)]
                {
                    self.source_reads += 1;
                }
                #[cfg(test)]
                if let Some(hook) = &mut self.decode_hook {
                    hook(&path);
                }
                decode_cache_thumbnail(&path, current.thumb_px, &self.raw)
            }))
            .ok()
            .flatten()
            .ok_or(CacheThumbnailError::Unreadable)?;
            #[cfg(test)]
            if let Some(hook) = &mut self.save_hook {
                hook(&path, &catalog)?;
            }
            save_cache_thumbnail(
                &path,
                decoded,
                &catalog,
                mtime,
                stamp.body_size,
                current.thumb_px,
                current.thumb_quality,
                Some(&current.books_root),
            )
        })?;
        match result {
            _ if self.stopping.load(Ordering::Acquire)
                || !work.is_admitted()
                || catalog.is_retired() =>
            {
                Ok(Creation::Outcome(CreateOutcome::Cancelled))
            }
            Ok(_) => Ok(Creation::Outcome(CreateOutcome::Created)),
            Err(CacheThumbnailError::Cancelled) => Ok(Creation::Outcome(CreateOutcome::Cancelled)),
            Err(CacheThumbnailError::Save(error))
                if crate::file_list_db::sqlite_corrupt(&error) =>
            {
                self.bad_catalog(folder, &error);
                Ok(Creation::Outcome(CreateOutcome::Cancelled))
            }
            Err(CacheThumbnailError::Save(error)) => Err(Failure::Work(error.to_string())),
            Err(CacheThumbnailError::Unreadable) => {
                #[cfg(test)]
                {
                    self.source_reads += 1;
                }
                match Self::metadata_stamp(&path) {
                    Ok((after, _)) if after == stamp => {
                        Ok(Creation::Outcome(CreateOutcome::Unreadable(stamp)))
                    }
                    _ => {
                        (self.request_recheck)(path);
                        Ok(Creation::Outcome(CreateOutcome::Cancelled))
                    }
                }
            }
        }
    }
}

pub(super) struct CountFolder {
    work: CatalogWork,
    catalog: CountCatalog,
}

impl Backend for Thumbnails {
    type Admission = crate::catalog::CatalogAdmission;
    type Folder = CountFolder;

    fn targets<'a>(&self, settings: &'a SettingsSnapshot) -> &'a [Target] {
        &settings.targets
    }
    fn admission(&self) -> Self::Admission {
        CatalogWork::capture(&self.cache_dir).identity().1
    }
    fn reset_review(&mut self) {
        self.bad_catalogs.clear();
        self.bad_catalogs_reported = false;
    }
    fn finish_review(&mut self) {
        self.log_bad_catalogs();
    }
    fn folder_failed(&self, folder: &Path) -> bool {
        self.catalog_failed(folder)
    }
    fn open_folder(&mut self, row: &Row, unknown: bool) -> Result<Read<CountFolder>, Failure> {
        if self.catalog_failed(row.folder()) {
            return Ok(Read::Bad);
        }
        let work = CatalogWork::capture(&self.cache_dir);
        let source = row.source_path();
        let folder = source.parent().expect("inventory file has a parent");
        #[cfg(test)]
        {
            self.catalog_opens += 1;
        }
        let opened = work.open_existing(folder).and_then(|opened| match opened {
            None => Ok(CountCatalog::Missing),
            Some(db) if unknown => db
                .thumbnail_stamps(&[], true)
                .map(|stamps| CountCatalog::Folded(Stamps::new(stamps, true))),
            Some(db) => Ok(CountCatalog::Exact(db)),
        });
        Ok(match opened {
            Ok(catalog) => Read::Ready(CountFolder { work, catalog }),
            Err(_) if !work.is_admitted() => Read::Cancelled,
            Err(error) => {
                self.bad_catalog(folder, &error);
                Read::Bad
            }
        })
    }
    fn row_complete(&mut self, folder: &mut CountFolder, row: &Row) -> Result<Read<bool>, Failure> {
        Ok(match folder.catalog.matches(row) {
            Ok(done) => Read::Ready(done),
            Err(_) if !folder.work.is_admitted() => Read::Cancelled,
            Err(error) => {
                self.bad_catalog(row.folder(), &error);
                Read::Bad
            }
        })
    }
    fn check_rows(&mut self, rows: &[Row]) -> Result<Read<Vec<bool>>, Failure> {
        Ok(match self.catalog_stamps(rows) {
            Read::Ready(stamps) => {
                Read::Ready(rows.iter().map(|row| stamps.matches(row)).collect())
            }
            Read::Bad => Read::Bad,
            Read::Cancelled => Read::Cancelled,
        })
    }
    fn create(
        &mut self,
        candidate: &Candidate<Self::Admission>,
        target: Option<&Target>,
        settings: &SharedSettings,
        db: &mut IdlePrepareDb,
    ) -> Result<Creation, Failure> {
        self.create_one(candidate, target, settings, db)
    }
}
pub(super) struct Stamps {
    exact: HashMap<String, (i64, i64)>,
    folded: HashMap<String, Vec<(i64, i64)>>,
}

enum CountCatalog {
    Missing,
    Exact(crate::catalog::CatalogDb),
    Folded(Stamps),
}

impl CountCatalog {
    fn matches(&self, row: &Row) -> rusqlite::Result<bool> {
        match self {
            Self::Missing => Ok(false),
            Self::Folded(stamps) => Ok(stamps.matches(row)),
            Self::Exact(db) => Ok(db
                .thumbnail_stamp(row.real_name.as_deref().unwrap_or(row.name()))?
                == Some(signature(row))),
        }
    }
}

fn signature(row: &Row) -> (i64, i64) {
    row.body_stamp()
        .map_or((row.sig_mtime, row.sig_size), |(ms, size)| {
            (ms.max(0) / 1000, size)
        })
}
impl Stamps {
    pub(super) fn new(exact: HashMap<String, (i64, i64)>, all_names: bool) -> Self {
        let mut folded: HashMap<String, Vec<(i64, i64)>> = HashMap::new();
        if all_names {
            for (name, stamp) in &exact {
                folded.entry(name.to_lowercase()).or_default().push(*stamp);
            }
        }
        Self { exact, folded }
    }
    pub(super) fn matches(&self, row: &Row) -> bool {
        let (mtime, size) = signature(row);
        self.matches_signature(row, mtime, size)
    }
    fn matches_signature(&self, row: &Row, mtime: i64, size: i64) -> bool {
        let stamp = (mtime, size);
        if let Some(name) = &row.real_name {
            self.exact.get(name) == Some(&stamp)
        } else {
            self.folded
                .get(&row.name().to_lowercase())
                .is_some_and(|stamps| stamps.contains(&stamp))
        }
    }
}
