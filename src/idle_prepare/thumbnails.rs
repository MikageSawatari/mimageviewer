//! Thumbnail preparation. All inventory and catalog IO happens on the owner
//! worker, one page, one catalog, or one image at a time.
use super::db::{Counts, IdlePrepareDb, ItemStamp};
use super::decision::{Failure, Kind, Observation, Policy};
use super::inventory::{Changes, InventoryChanges, ListState};
use super::list::{PAGE, Reader, Row};
use super::observations::{Conditions, observe};
use super::owner::{CreateOutcome, Search, Work};
use crate::catalog::CatalogWork;
use crate::io_semaphore::{GlobalIoSemaphore, IoPriority};
use crate::metadata_ownership::{contains, root_key};
use crate::path_key::ExistingPathCasingCache;
use crate::settings::{IdlePrepareRange, Settings};
use crate::thumb_loader::{CacheThumbnailError, decode_cache_thumbnail, save_cache_thumbnail};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub id: Uuid,
    pub root: PathBuf,
    key: String,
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

    fn counts_signature(&self) -> String {
        serde_json::to_string(
            &self
                .targets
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
        let target = self.targets.iter().find(|t| contains(&t.key, &row.key))?;
        (row.sig_mtime >= cutoff(at_ms, target.range)).then_some(target)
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

#[derive(Clone, Debug, Default)]
pub(crate) struct Progress {
    pub counts: BTreeMap<Uuid, Counts>,
    pub mean_ms: Option<f64>,
    pub skipped: usize,
    pub(crate) targets: Vec<Target>,
}

#[derive(Clone)]
struct CheckedRow {
    row: Row,
    check: Option<Check>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    Needed,
    Complete,
    Skipped,
}

struct CountPlan {
    cursor: i64,
    pending: VecDeque<i64>,
    end: bool,
    counts: BTreeMap<Uuid, Counts>,
    has_candidate: bool,
}

struct BuildPlan {
    cursor: Option<(i64, i64)>,
    page: VecDeque<CheckedRow>,
    end: bool,
    counts: BTreeMap<Uuid, Counts>,
}

enum Stage {
    Counting(CountPlan),
    Building(BuildPlan),
    Done,
    NotReady,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Review,
    Incremental,
}

#[derive(Clone, Debug)]
pub(crate) struct Candidate {
    row: Row,
    favorite: Uuid,
    source: Source,
    admission: crate::catalog::CatalogAdmission,
}

struct Missing {
    root: PathBuf,
    retry_at: Option<Instant>,
}

pub(crate) type ReadListState = Arc<dyn Fn(&Path) -> (ListState, bool) + Send + Sync>;
pub(crate) type RequestRecheck = Arc<dyn Fn(PathBuf) -> bool + Send + Sync>;

#[cfg(test)]
type PathHook = Box<dyn FnMut(&Path) + Send>;
#[cfg(test)]
type SaveHook =
    Box<dyn FnMut(&Path, &crate::catalog::CatalogDb) -> Result<(), CacheThumbnailError> + Send>;

pub(crate) struct ThumbnailWork {
    shared_settings: SharedSettings,
    settings: Arc<SettingsSnapshot>,
    inventory: InventoryChanges,
    request_recheck: RequestRecheck,
    list_state: ReadListState,
    conditions: Box<dyn Conditions>,
    reader: Reader,
    cache_dir: PathBuf,
    data_dir: PathBuf,
    io: Arc<GlobalIoSemaphore>,
    raw: Arc<crate::raw::RawDevelopExecutor>,
    stage: Stage,
    review_at: i64,
    review_only: Option<Uuid>,
    increases: BTreeSet<String>,
    incremental: Option<CheckedRow>,
    missing: BTreeMap<Uuid, Missing>,
    bad_catalogs: BTreeSet<String>,
    bad_catalogs_reported: bool,
    now: Instant,
    progress: Arc<Mutex<Progress>>,
    recent: VecDeque<Duration>,
    counts_dirty: bool,
    stopping: Arc<std::sync::atomic::AtomicBool>,
    #[cfg(test)]
    decode_hook: Option<PathHook>,
    #[cfg(test)]
    metadata_hook: Option<PathHook>,
    #[cfg(test)]
    save_hook: Option<SaveHook>,
    #[cfg(test)]
    catalog_opens: usize,
    #[cfg(test)]
    source_reads: usize,
}

impl ThumbnailWork {
    pub(crate) fn new(
        data_dir: PathBuf,
        cache_dir: PathBuf,
        settings: SharedSettings,
        inventory: InventoryChanges,
        request_recheck: RequestRecheck,
        list_state: ReadListState,
        conditions: Box<dyn Conditions>,
        io: Arc<GlobalIoSemaphore>,
        raw: Arc<crate::raw::RawDevelopExecutor>,
    ) -> Self {
        let snapshot = settings.latest();
        Self {
            shared_settings: settings,
            settings: snapshot,
            inventory,
            request_recheck,
            list_state,
            conditions,
            reader: Reader::new(&data_dir),
            cache_dir,
            data_dir,
            io,
            raw,
            stage: Stage::NotReady,
            review_at: 0,
            review_only: None,
            increases: BTreeSet::new(),
            incremental: None,
            missing: BTreeMap::new(),
            bad_catalogs: BTreeSet::new(),
            bad_catalogs_reported: false,
            now: Instant::now(),
            progress: Arc::new(Mutex::new(Progress::default())),
            recent: VecDeque::new(),
            counts_dirty: false,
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

    pub(crate) fn progress(&self) -> Arc<Mutex<Progress>> {
        self.progress.clone()
    }

    pub(crate) fn set_stopping(&mut self, flag: Arc<std::sync::atomic::AtomicBool>) {
        self.stopping = flag;
    }

    fn start_count(&mut self, only: Option<Uuid>) {
        self.review_at = self.conditions.wall_ms();
        self.review_only = only;
        let counts = self
            .settings
            .targets
            .iter()
            .filter(|t| only.is_none_or(|id| id == t.id))
            .map(|t| {
                (
                    t.id,
                    Counts {
                        target: 0,
                        completed: 0,
                        counted_at_ms: self.review_at,
                    },
                )
            })
            .collect();
        self.stage = Stage::Counting(CountPlan {
            cursor: 0,
            pending: VecDeque::new(),
            end: false,
            counts,
            has_candidate: false,
        });
    }

    fn reset(&mut self, db: &IdlePrepareDb) -> Result<(), Failure> {
        let latest = self.shared_settings.latest();
        if db.ensure_counts_scope(Kind::Thumbnail, &latest.counts_signature())?
            || latest.targets != self.settings.targets
        {
            let mut progress = self.progress.lock().unwrap();
            progress.counts.clear();
            progress.targets = latest.targets.clone();
        }
        self.settings = latest;
        self.increases.clear();
        self.incremental = None;
        self.missing.clear();
        self.bad_catalogs.clear();
        self.bad_catalogs_reported = false;
        self.counts_dirty = false;
        self.start_count(None);
        Ok(())
    }

    fn favorite_list_state(&self, id: Uuid) -> (ListState, bool) {
        self.settings
            .targets
            .iter()
            .find(|t| t.id == id)
            .map_or((ListState::Missing, false), |t| (self.list_state)(&t.root))
    }

    fn publish_counts(&self, db: &IdlePrepareDb, id: Uuid, count: Counts) -> Result<(), Failure> {
        let (state, full_pending) = self.favorite_list_state(id);
        // The next find_step consumes Full and restarts the traversal. Keep
        // the previous snapshot until then, even if the list is Building.
        if full_pending {
            return Ok(());
        }
        match state {
            ListState::Ready => {
                db.save_counts(id, Kind::Thumbnail, count)?;
                self.progress.lock().unwrap().counts.insert(id, count);
            }
            ListState::Building => {
                db.clear_counts(id, Kind::Thumbnail)?;
                self.progress.lock().unwrap().counts.remove(&id);
            }
            ListState::Missing => {}
        }
        Ok(())
    }

    fn target_id(&self, row: &Row) -> Option<Uuid> {
        self.settings.target(row, self.review_at).map(|t| t.id)
    }

    fn eligible(&self, row: &Row, only: Option<Uuid>) -> bool {
        self.target_id(row)
            .is_some_and(|id| only.is_none_or(|only| only == id) && !self.missing.contains_key(&id))
    }

    fn stamp(row: &Row) -> Option<ItemStamp> {
        let (body_mtime_ms, body_size) = row.body_stamp()?;
        Some(ItemStamp {
            item_key: row.key.clone(),
            body_mtime_ms,
            body_size,
        })
    }

    fn skipped(db: &IdlePrepareDb, row: &Row) -> Result<bool, Failure> {
        match Self::stamp(row) {
            Some(stamp) => Ok(db.is_skipped(Kind::Thumbnail, &stamp)?),
            None => Ok(false),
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
    fn catalog_stamps(&mut self, rows: &[Row]) -> CatalogRead {
        let source = rows[0].source_path();
        let folder = source.parent().expect("inventory file has a parent");
        if self.catalog_failed(folder) {
            return CatalogRead::Bad;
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
            Ok(stamps) => CatalogRead::Ready(Stamps::new(stamps, all_names)),
            Err(_) if !work.is_admitted() => CatalogRead::Cancelled,
            Err(e) => {
                self.bad_catalog(folder, &e);
                CatalogRead::Bad
            }
        }
    }

    fn count_step(
        &mut self,
        mut plan: CountPlan,
        db: &IdlePrepareDb,
    ) -> Result<Search<Candidate>, Failure> {
        if plan.cursor == 0 && plan.pending.is_empty() && !plan.end {
            self.review_at = self.conditions.wall_ms();
        }
        let oldest = self.review_cutoff();
        if let Some(&folder) = plan.pending.front() {
            let reader = self.reader.clone();
            let work = CatalogWork::capture(&self.cache_dir);
            let mut catalog = None;
            let mut counts = BTreeMap::<Uuid, (i64, i64)>::new();
            let mut has_candidate = false;
            let result = reader.visit_folder(folder, oldest, |row, unknown| {
                if !self.eligible(&row, self.review_only) {
                    return Ok(true);
                }
                if catalog.is_none() {
                    if self.catalog_failed(row.folder()) {
                        catalog = Some(CountCatalog::Bad);
                    } else {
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
                        match opened {
                            Ok(opened) => catalog = Some(opened),
                            Err(_) if !work.is_admitted() => return Ok(false),
                            Err(error) => {
                                self.bad_catalog(row.folder(), &error);
                                catalog = Some(CountCatalog::Bad);
                            }
                        }
                    }
                }
                let done = match catalog.as_ref().unwrap().matches(&row) {
                    Ok(done) => done,
                    Err(_) if !work.is_admitted() => return Ok(false),
                    Err(error) => {
                        self.bad_catalog(row.folder(), &error);
                        catalog = Some(CountCatalog::Bad);
                        for count in counts.values_mut() {
                            count.1 = 0;
                        }
                        has_candidate = false;
                        false
                    }
                };
                let count = counts.entry(self.target_id(&row).unwrap()).or_default();
                count.0 += 1;
                if done {
                    count.1 += 1;
                } else if !matches!(catalog, Some(CountCatalog::Bad)) && !Self::skipped(db, &row)? {
                    has_candidate = true;
                }
                Ok(true)
            })?;
            match result {
                None => {
                    self.stage = Stage::NotReady;
                    return Ok(Search::Exhausted);
                }
                Some(false) => {} // invalidated catalog: retry the same unit after the hold
                Some(true) => {
                    plan.pending.pop_front();
                    for (id, (target, completed)) in counts {
                        let count = plan.counts.get_mut(&id).unwrap();
                        count.target += target;
                        count.completed += completed;
                    }
                    plan.has_candidate |= has_candidate;
                }
            }
        } else if !plan.end {
            let Some(rows) = self.reader.folder_page(plan.cursor)? else {
                self.stage = Stage::NotReady;
                return Ok(Search::Exhausted);
            };
            plan.end = rows.len() < PAGE;
            if let Some(&last) = rows.last() {
                plan.cursor = last;
            }
            plan.pending.extend(rows);
        } else {
            let at = self.conditions.wall_ms();
            for (&id, count) in &mut plan.counts {
                count.counted_at_ms = at;
                self.publish_counts(db, id, *count)?;
            }
            self.stage = if plan.has_candidate {
                let counts = plan
                    .counts
                    .into_iter()
                    .map(|(id, c)| {
                        (
                            id,
                            Counts {
                                target: 0,
                                completed: 0,
                                counted_at_ms: c.counted_at_ms,
                            },
                        )
                    })
                    .collect();
                Stage::Building(BuildPlan {
                    cursor: None,
                    page: VecDeque::new(),
                    end: false,
                    counts,
                })
            } else {
                Stage::Done
            };
            if matches!(self.stage, Stage::Done)
                && self.increases.is_empty()
                && self.missing.is_empty()
            {
                self.log_bad_catalogs();
                return Ok(Search::Exhausted);
            }
            return Ok(Search::More);
        }
        self.stage = Stage::Counting(plan);
        Ok(Search::More)
    }

    fn review_cutoff(&self) -> i64 {
        self.settings
            .targets
            .iter()
            .filter(|t| self.review_only.is_none_or(|id| id == t.id))
            .map(|t| cutoff(self.review_at, t.range))
            .min()
            .unwrap_or(i64::MIN)
    }

    fn merge_increases(&mut self, db: &IdlePrepareDb) -> Result<(), Failure> {
        let (changes, _finished) = self.inventory.take();
        // Taking the explicit completion frees the single recheck slot. Any
        // actual row mutation is delivered separately in changes.
        match changes {
            Changes::Full => self.reset(db)?,
            Changes::Paths(paths) => {
                for (key, _) in paths {
                    if self
                        .incremental
                        .as_ref()
                        .is_some_and(|item| item.row.key == key)
                    {
                        self.incremental = None;
                    }
                    self.increases.insert(key);
                    if self.increases.len() > 5_000 {
                        self.reset(db)?;
                        break;
                    }
                }
            }
        }
        Ok(())
    }

    fn incremental_step(
        &mut self,
        db: &IdlePrepareDb,
    ) -> Result<Option<Search<Candidate>>, Failure> {
        if let Some(mut item) = self.incremental.take() {
            if self.eligible(&item.row, None) {
                match item.check {
                    Some(Check::Needed) => {
                        let candidate = Candidate {
                            row: item.row.clone(),
                            favorite: self.target_id(&item.row).unwrap(),
                            source: Source::Incremental,
                            admission: CatalogWork::capture(&self.cache_dir).identity().1,
                        };
                        self.incremental = Some(item);
                        return Ok(Some(Search::Found(candidate)));
                    }
                    Some(check @ (Check::Complete | Check::Skipped)) => {
                        self.update_review_row(&item.row.key, Some(&item.row), Some(check));
                    }
                    None => {
                        item.check = match self.catalog_stamps(std::slice::from_ref(&item.row)) {
                            CatalogRead::Ready(stamps) => {
                                Some(Self::check(&stamps, &item.row, db)?)
                            }
                            CatalogRead::Bad => Some(Check::Skipped),
                            CatalogRead::Cancelled => None,
                        };
                        self.incremental = Some(item);
                        return Ok(Some(Search::More));
                    }
                }
            }
        }
        if let Some(key) = self.increases.pop_first() {
            if matches!(self.stage, Stage::Done) {
                // An arrival can wake a review that finished days ago. Use
                // the start of this incremental review for its date range.
                self.review_at = self.conditions.wall_ms();
            }
            // An actual image can arrive as a Folder scope when it replaced a
            // directory. Look up every exact key, never descend the folder.
            let row = self.reader.by_key(&key)?;
            self.update_review_row(&key, row.as_ref(), None);
            if let Some(row) = row {
                if self.eligible(&row, None) {
                    self.incremental = Some(CheckedRow { row, check: None });
                }
            }
            return Ok(Some(Search::More));
        }
        Ok(None)
    }

    fn update_review_row(&mut self, key: &str, row: Option<&Row>, check: Option<Check>) {
        if let Stage::Building(plan) = &mut self.stage {
            if let Some(row) = row {
                for item in plan.page.iter_mut().filter(|item| item.row.key == key) {
                    item.row = row.clone();
                    item.check = check;
                }
            } else {
                plan.page.retain(|item| item.row.key != key);
            }
        }
    }

    fn check(stamps: &Stamps, row: &Row, db: &IdlePrepareDb) -> Result<Check, Failure> {
        if stamps.matches(row) {
            Ok(Check::Complete)
        } else if Self::skipped(db, row)? {
            Ok(Check::Skipped)
        } else {
            Ok(Check::Needed)
        }
    }

    fn count_build(plan: &mut BuildPlan, id: Uuid, complete: bool) {
        if let Some(count) = plan.counts.get_mut(&id) {
            count.target += 1;
            if complete {
                count.completed += 1;
            }
        }
    }

    fn build_step(
        &mut self,
        mut plan: BuildPlan,
        db: &IdlePrepareDb,
    ) -> Result<Search<Candidate>, Failure> {
        while plan.page.front().is_some_and(|r| {
            matches!(r.check, Some(Check::Complete | Check::Skipped))
                || !self.eligible(&r.row, self.review_only)
                || self.catalog_failed(r.row.folder())
        }) {
            let row = plan.page.pop_front().unwrap();
            if self.eligible(&row.row, self.review_only) {
                Self::count_build(
                    &mut plan,
                    self.target_id(&row.row).unwrap(),
                    row.check == Some(Check::Complete) && !self.catalog_failed(row.row.folder()),
                );
            }
        }
        if let Some(first) = plan.page.front() {
            if first.check == Some(Check::Needed) {
                let item = Candidate {
                    row: first.row.clone(),
                    favorite: self.target_id(&first.row).unwrap(),
                    source: Source::Review,
                    admission: CatalogWork::capture(&self.cache_dir).identity().1,
                };
                self.stage = Stage::Building(plan);
                return Ok(Search::Found(item));
            }
            let folder = first.row.folder_id;
            let rows = plan
                .page
                .iter()
                .filter(|r| r.row.folder_id == folder && r.check.is_none())
                .map(|r| r.row.clone())
                .collect::<Vec<_>>();
            let read = self.catalog_stamps(&rows);
            if !matches!(read, CatalogRead::Cancelled) {
                for item in plan
                    .page
                    .iter_mut()
                    .filter(|r| r.row.folder_id == folder && r.check.is_none())
                {
                    item.check = Some(match &read {
                        CatalogRead::Ready(stamps) => Self::check(stamps, &item.row, db)?,
                        CatalogRead::Bad => Check::Skipped,
                        CatalogRead::Cancelled => unreachable!(),
                    });
                }
            }
        } else if !plan.end {
            let oldest = self.review_cutoff();
            let Some(rows) = self.reader.newest_page(plan.cursor, oldest)? else {
                self.stage = Stage::NotReady;
                return Ok(Search::Exhausted);
            };
            plan.end = rows.len() < PAGE;
            if let Some(last) = rows.last() {
                plan.cursor = Some(last.newest_cursor());
            }
            plan.page.extend(
                rows.into_iter()
                    .filter(|row| self.eligible(row, self.review_only))
                    .map(|row| CheckedRow { row, check: None }),
            );
        } else {
            // Use the completed build traversal's counts. This also includes
            // items the manual creator finished while a hold was in effect.
            let now = self.conditions.wall_ms();
            if self.counts_dirty {
                let counts = self.progress.lock().unwrap().counts.clone();
                for (id, count) in counts {
                    if !plan.counts.contains_key(&id) || self.missing.contains_key(&id) {
                        self.publish_counts(db, id, count)?;
                    }
                }
            }
            for (id, mut count) in plan.counts {
                if !self.missing.contains_key(&id) {
                    count.counted_at_ms = now;
                    self.publish_counts(db, id, count)?;
                }
            }
            self.counts_dirty = false;
            self.stage = Stage::Done;
            return Ok(Search::More);
        }
        self.stage = Stage::Building(plan);
        Ok(Search::More)
    }

    fn save_progress(&mut self, db: &IdlePrepareDb) -> Result<(), Failure> {
        if self.counts_dirty {
            let counts = self.progress.lock().unwrap().counts.clone();
            for (id, count) in counts {
                self.publish_counts(db, id, count)?;
            }
            self.counts_dirty = false;
        }
        Ok(())
    }

    fn done_step(&mut self, db: &IdlePrepareDb) -> Result<Search<Candidate>, Failure> {
        self.save_progress(db)?;
        self.log_bad_catalogs();
        let next = self.now + super::decision::CONDITION_INTERVAL;
        for item in self.missing.values_mut() {
            item.retry_at.get_or_insert(next);
        }
        if let Some((&id, item)) = self
            .missing
            .iter_mut()
            .find(|(_, m)| m.retry_at.is_some_and(|t| t <= self.now))
        {
            #[cfg(test)]
            {
                self.source_reads += 1;
            }
            if item.root.try_exists().unwrap_or(false) {
                self.missing.remove(&id);
                self.start_count(Some(id));
            } else {
                item.retry_at = Some(next);
            }
            return Ok(Search::More);
        }
        Ok(self
            .missing
            .values()
            .next()
            .map_or(Search::Exhausted, |m| Search::MissingDrive(m.root.clone())))
    }

    fn consume(&mut self, candidate: &Candidate) {
        match candidate.source {
            Source::Incremental => {
                self.incremental.take();
            }
            Source::Review => {
                if let Stage::Building(plan) = &mut self.stage {
                    plan.page.pop_front();
                }
            }
        }
    }

    fn record_completed(&mut self, id: Uuid, source: Source, created: bool, elapsed: Duration) {
        let can_increment =
            source == Source::Review && self.favorite_list_state(id) == (ListState::Ready, false);
        let mut progress = self.progress.lock().unwrap();
        if created {
            self.recent.push_back(elapsed);
            if self.recent.len() > 100 {
                self.recent.pop_front();
            }
            progress.mean_ms = Some(
                self.recent
                    .iter()
                    .map(|d| d.as_secs_f64() * 1000.0)
                    .sum::<f64>()
                    / self.recent.len() as f64,
            );
        }
        if can_increment && let Some(count) = progress.counts.get_mut(&id) {
            // Counts are the last review's target snapshot; changes during a
            // review cannot make the displayed completed exceed that snapshot.
            count.completed = (count.completed + 1).min(count.target);
            self.counts_dirty = true;
        }
    }

    fn metadata_stamp(path: &Path) -> std::io::Result<(ItemStamp, i64)> {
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

    fn missing_path(error: &std::io::Error) -> bool {
        error.kind() == std::io::ErrorKind::NotFound
            // Windows reports disconnected devices / shares with these
            // errors instead of ERROR_PATH_NOT_FOUND.
            || matches!(error.raw_os_error(), Some(15 | 21 | 53 | 55 | 67 | 1167 | 1231))
    }

    fn create_one(
        &mut self,
        candidate: &Candidate,
        db: &mut IdlePrepareDb,
    ) -> Result<CreateOutcome, Failure> {
        use std::sync::atomic::Ordering;
        if self.stopping.load(Ordering::Acquire) {
            return Ok(CreateOutcome::Cancelled);
        }
        if self.catalog_failed(candidate.row.folder()) {
            return Ok(CreateOutcome::Cancelled);
        }
        let work = CatalogWork::with_admission(&self.cache_dir, candidate.admission);
        if !work.is_admitted() {
            return Ok(CreateOutcome::Cancelled);
        }
        let io = self.io.clone();
        let _permit = io.acquire(IoPriority::Low);
        if self.stopping.load(Ordering::Acquire) || !work.is_admitted() {
            return Ok(CreateOutcome::Cancelled);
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
            return Ok(CreateOutcome::Cancelled);
        }
        let (stamp, mtime) = match metadata {
            Ok(stamp) => stamp,
            Err(error) => {
                if Self::missing_path(&error) {
                    if spelling_known {
                        (self.request_recheck)(path.clone());
                    }
                    if let Some(target) = self
                        .settings
                        .targets
                        .iter()
                        .find(|t| t.id == candidate.favorite)
                    {
                        #[cfg(test)]
                        {
                            self.source_reads += 1;
                        }
                        let missing = match target.root.try_exists() {
                            Ok(exists) => !exists,
                            Err(error) if Self::missing_path(&error) => true,
                            Err(error) => {
                                crate::logger::log(format!(
                                    "idle_prepare: source root {:?}: {error}",
                                    target.root
                                ));
                                false
                            }
                        };
                        if missing {
                            self.missing.insert(
                                target.id,
                                Missing {
                                    root: target.root.clone(),
                                    retry_at: None,
                                },
                            );
                        }
                    }
                } else {
                    crate::logger::log(format!("idle_prepare: image metadata {path:?}: {error}"));
                }
                return Ok(CreateOutcome::Cancelled);
            }
        };
        let name = path.file_name().and_then(|name| name.to_str());
        if candidate.row.body_stamp() != Some((stamp.body_mtime_ms, stamp.body_size))
            || candidate.row.real_name.as_deref() != name
        {
            (self.request_recheck)(path.clone());
        }
        let Some(folder) = path.parent() else {
            return Ok(CreateOutcome::Cancelled);
        };
        let result = work.open_existing(folder).and_then(|db| match (db, name) {
            (Some(db), Some(name)) => db.thumbnail_stamp(name),
            _ => Ok(None),
        });
        if !work.is_admitted() {
            return Ok(CreateOutcome::Cancelled);
        }
        let cached = match result {
            Ok(stamp) => stamp,
            Err(_) if !work.is_admitted() => return Ok(CreateOutcome::Cancelled),
            Err(e) => {
                self.bad_catalog(folder, &e);
                return Ok(CreateOutcome::Cancelled);
            }
        };
        if cached == Some((mtime, stamp.body_size)) {
            return Ok(CreateOutcome::AlreadyExists);
        }
        if db.is_skipped(Kind::Thumbnail, &stamp)? {
            return Ok(CreateOutcome::Cancelled);
        }
        let catalog = match work.open(folder) {
            Ok(catalog) => catalog,
            Err(_) if !work.is_admitted() => return Ok(CreateOutcome::Cancelled),
            Err(error) if crate::file_list_db::sqlite_corrupt(&error) => {
                self.bad_catalog(folder, &error);
                return Ok(CreateOutcome::Cancelled);
            }
            Err(error) => return Err(error.into()),
        };
        if self.stopping.load(Ordering::Acquire) || !work.is_admitted() || catalog.is_retired() {
            return Ok(CreateOutcome::Cancelled);
        }
        let current = self.shared_settings.latest();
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
                Ok(CreateOutcome::Cancelled)
            }
            Ok(_) => Ok(CreateOutcome::Created),
            Err(CacheThumbnailError::Cancelled) => Ok(CreateOutcome::Cancelled),
            Err(CacheThumbnailError::Save(error))
                if crate::file_list_db::sqlite_corrupt(&error) =>
            {
                self.bad_catalog(folder, &error);
                Ok(CreateOutcome::Cancelled)
            }
            Err(CacheThumbnailError::Save(error)) => Err(error.into()),
            Err(CacheThumbnailError::Unreadable) => {
                #[cfg(test)]
                {
                    self.source_reads += 1;
                }
                match Self::metadata_stamp(&path) {
                    Ok((after, _)) if after == stamp => Ok(CreateOutcome::Unreadable(stamp)),
                    _ => {
                        (self.request_recheck)(path);
                        Ok(CreateOutcome::Cancelled)
                    }
                }
            }
        }
    }
}

impl Work for ThumbnailWork {
    type Candidate = Candidate;
    fn load_bookkeeping(&mut self, db: &IdlePrepareDb) -> Result<(), Failure> {
        db.ensure_counts_scope(Kind::Thumbnail, &self.settings.counts_signature())?;
        let mut counts = BTreeMap::new();
        for target in &self.settings.targets {
            if (self.list_state)(&target.root).0 == ListState::Building {
                db.clear_counts(target.id, Kind::Thumbnail)?;
            } else if let Some(count) = db.counts(target.id, Kind::Thumbnail)? {
                counts.insert(target.id, count);
            }
        }
        let skipped = db.skipped_count()?;
        let mut progress = self.progress.lock().unwrap();
        progress.counts = counts;
        progress.skipped = skipped;
        progress.targets = self.settings.targets.clone();
        Ok(())
    }
    fn update_skipped_count(&mut self, db: &IdlePrepareDb) -> Result<(), Failure> {
        let skipped = db.skipped_count()?;
        self.progress.lock().unwrap().skipped = skipped;
        Ok(())
    }
    fn observe(&mut self, _: &Policy, now: Instant) -> Observation {
        self.now = now;
        let latest = self.shared_settings.latest();
        observe(
            self.conditions.as_ref(),
            now,
            latest.quiet,
            latest.min_free_bytes,
            &self.cache_dir,
            &self.data_dir,
        )
    }
    fn reset_plan(&mut self, db: &mut IdlePrepareDb) -> Result<(), Failure> {
        self.reset(db)
    }
    fn discard_checks(&mut self) {
        if let Stage::Building(plan) = &mut self.stage {
            for item in &mut plan.page {
                item.check = None;
            }
        }
        if let Some(item) = &mut self.incremental {
            item.check = None;
        }
    }
    fn find_step(&mut self, _: Kind, db: &mut IdlePrepareDb) -> Result<Search<Candidate>, Failure> {
        self.merge_increases(db)?;
        if matches!(self.stage, Stage::NotReady) && !self.increases.is_empty() {
            self.start_count(None);
        }
        // Finish the counting snapshot before creating anything. Notifications
        // accumulated meanwhile take precedence when we enter the build stage.
        if !matches!(self.stage, Stage::Counting(_) | Stage::NotReady) {
            if let Some(search) = self.incremental_step(db)? {
                return Ok(search);
            }
        }
        match std::mem::replace(&mut self.stage, Stage::NotReady) {
            Stage::Counting(plan) => self.count_step(plan, db),
            Stage::Building(plan) => self.build_step(plan, db),
            Stage::Done => {
                self.stage = Stage::Done;
                self.done_step(db)
            }
            Stage::NotReady => Ok(Search::Exhausted),
        }
    }
    fn create(
        &mut self,
        _: Kind,
        candidate: Candidate,
        db: &mut IdlePrepareDb,
    ) -> Result<CreateOutcome, Failure> {
        self.consume(&candidate);
        let started = Instant::now();
        let result = self.create_one(&candidate, db)?;
        if candidate.source == Source::Review && !self.missing.contains_key(&candidate.favorite) {
            if let Stage::Building(plan) = &mut self.stage {
                Self::count_build(
                    plan,
                    candidate.favorite,
                    matches!(
                        result,
                        CreateOutcome::Created | CreateOutcome::AlreadyExists
                    ),
                );
            }
        }
        if matches!(
            result,
            CreateOutcome::Created | CreateOutcome::AlreadyExists
        ) {
            if candidate.source == Source::Incremental {
                self.update_review_row(
                    &candidate.row.key,
                    Some(&candidate.row),
                    Some(Check::Complete),
                );
            }
            self.record_completed(
                candidate.favorite,
                candidate.source,
                matches!(result, CreateOutcome::Created),
                started.elapsed(),
            );
        }
        Ok(result)
    }
}

struct Stamps {
    exact: HashMap<String, (i64, i64)>,
    folded: HashMap<String, Vec<(i64, i64)>>,
}

enum CatalogRead {
    Ready(Stamps),
    Bad,
    Cancelled,
}

enum CountCatalog {
    Missing,
    Bad,
    Exact(crate::catalog::CatalogDb),
    Folded(Stamps),
}

impl CountCatalog {
    fn matches(&self, row: &Row) -> rusqlite::Result<bool> {
        match self {
            Self::Missing | Self::Bad => Ok(false),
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
    fn new(exact: HashMap<String, (i64, i64)>, all_names: bool) -> Self {
        let mut folded: HashMap<String, Vec<(i64, i64)>> = HashMap::new();
        if all_names {
            for (name, stamp) in &exact {
                folded.entry(name.to_lowercase()).or_default().push(*stamp);
            }
        }
        Self { exact, folded }
    }
    fn matches(&self, row: &Row) -> bool {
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

#[cfg(test)]
mod tests;
