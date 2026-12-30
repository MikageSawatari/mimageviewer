//! Kind-independent bounded review, inventory delivery and progress.
use super::auto_tags::AutoTags;
use super::captions::Captions;
use super::db::{Counts, IdlePrepareDb, ItemStamp};
#[cfg(test)]
use super::decision::WaitReason;
use super::decision::{Failure, GpuWait, Kind, KindSet, Observation, Policy};
use super::gpu::{GpuGate, NativeCounters};
use super::inventory::{Changes, InventoryChanges, ListState, Scope};
use super::list::{PAGE, Reader, Row};
use super::observations::{Conditions, observe};
use super::owner::{Admission, CreateOutcome, Preparation, Search, Work};
use super::thumbnails::{SettingsSnapshot, SharedSettings, Target, Thumbnails, cutoff};
use crate::io_semaphore::GlobalIoSemaphore;
use crate::metadata_ownership::{contains, root_key};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};
use uuid::Uuid;

pub(super) fn target_for<'a>(targets: &'a [Target], row: &Row, at_ms: i64) -> Option<&'a Target> {
    let target = targets.iter().find(|t| contains(&t.key, &row.key))?;
    (row.sig_mtime >= cutoff(at_ms, target.range)).then_some(target)
}

pub(super) enum Read<T> {
    Ready(T),
    Bad,
    Cancelled,
}

pub(super) enum Creation {
    Outcome(CreateOutcome),
    MissingDrive(PathBuf),
}

pub(super) trait Backend: Send + 'static {
    type Admission: Clone + std::fmt::Debug;
    type Folder;

    fn targets<'a>(&self, settings: &'a SettingsSnapshot) -> &'a [Target];
    fn admission(&self) -> Self::Admission;
    fn counts_known(&self) -> bool {
        true
    }
    fn reset_review(&mut self);
    fn finish_review(&mut self);
    fn folder_failed(&self, folder: &Path) -> bool;
    fn open_folder(
        &mut self,
        row: &Row,
        unknown: bool,
        settings: &SettingsSnapshot,
    ) -> Result<Read<Self::Folder>, Failure>;
    fn row_complete(&mut self, folder: &mut Self::Folder, row: &Row)
    -> Result<Read<bool>, Failure>;
    fn check_rows(
        &mut self,
        rows: &[Row],
        settings: &SettingsSnapshot,
    ) -> Result<Read<Vec<bool>>, Failure>;
    fn create(
        &mut self,
        candidate: &Candidate<Self::Admission>,
        target: Option<&Target>,
        settings: &SharedSettings,
        admission: &Admission,
        conditions: &Arc<dyn Conditions>,
        db: &mut IdlePrepareDb,
    ) -> Result<Creation, Failure>;
}

#[derive(Clone, Debug, Default)]
struct KindProgress {
    pub counts: BTreeMap<Uuid, Counts>,
    pub unknown_completed: bool,
    pub mean_ms: Option<f64>,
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
    has_candidate: bool,
}

struct BuildPlan {
    cursor: Option<(i64, i64)>,
    page: VecDeque<CheckedRow>,
    end: bool,
    recount: Option<VecDeque<String>>,
}

#[derive(Clone, Copy)]
enum FolderLookup<'a> {
    Id(i64),
    Key(&'a str),
}

#[derive(Default)]
struct FolderScan {
    key: Option<String>,
    counts: BTreeMap<Uuid, (i64, i64)>,
    checked: BTreeMap<String, CheckedRow>,
    has_candidate: bool,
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
pub(crate) struct Candidate<A> {
    pub(super) row: Row,
    pub(super) favorite: Uuid,
    source: Source,
    pub(super) admission: A,
}

#[cfg(test)]
impl<A> Candidate<A> {
    pub(super) fn for_test(row: Row, favorite: Uuid, admission: A) -> Self {
        Self {
            row,
            favorite,
            source: Source::Review,
            admission,
        }
    }
}

struct Missing {
    root: PathBuf,
    retry_at: Option<Instant>,
}

pub(crate) type ReadListState = Arc<dyn Fn(&Path) -> (ListState, bool) + Send + Sync>;
pub(crate) type RequestRecheck = Arc<dyn Fn(PathBuf) -> bool + Send + Sync>;

#[derive(Clone, Debug, Default)]
pub(crate) struct Progress {
    pub counts: BTreeMap<Uuid, Counts>,
    pub unknown_completed: bool,
    pub mean_ms: Option<f64>,
    pub skipped: usize,
    pub(crate) targets: Vec<Target>,
}

#[derive(Clone)]
pub(crate) struct ProgressReader {
    kinds: BTreeMap<Kind, Arc<Mutex<KindProgress>>>,
    skipped: Arc<Mutex<usize>>,
}
impl ProgressReader {
    pub(crate) fn snapshot(&self, kind: Kind) -> Option<Progress> {
        let progress = self.kinds.get(&kind)?.lock().unwrap();
        Some(Progress {
            counts: progress.counts.clone(),
            unknown_completed: progress.unknown_completed,
            mean_ms: progress.mean_ms,
            targets: progress.targets.clone(),
            skipped: *self.skipped.lock().unwrap(),
        })
    }
}

struct Context {
    shared_settings: SharedSettings,
    inventory: InventoryChanges,
    list_state: ReadListState,
    conditions: Arc<dyn Conditions>,
    reader: Reader,
    cache_dir: PathBuf,
    data_dir: PathBuf,
    now: Instant,
}

struct Review<B: Backend> {
    kind: Kind,
    backend: B,
    settings: Arc<SettingsSnapshot>,
    pending: Changes,
    stage: Stage,
    review_at: i64,
    review_only: Option<Uuid>,
    folder_counts: BTreeMap<(String, Uuid), (i64, i64)>,
    incremental_folders: Option<BTreeMap<String, BTreeSet<String>>>,
    incremental: VecDeque<CheckedRow>,
    missing: BTreeMap<Uuid, Missing>,
    progress: Arc<Mutex<KindProgress>>,
    recent: VecDeque<Duration>,
    counts_dirty: BTreeSet<Uuid>,
    #[cfg(test)]
    source_root_reads: usize,
}

impl<B: Backend> Review<B> {
    fn new(kind: Kind, backend: B, settings: Arc<SettingsSnapshot>) -> Self {
        Self {
            kind,
            backend,
            settings,
            pending: Changes::default(),
            stage: Stage::NotReady,
            review_at: 0,
            review_only: None,
            folder_counts: BTreeMap::new(),
            incremental_folders: None,
            incremental: VecDeque::new(),
            missing: BTreeMap::new(),
            progress: Arc::new(Mutex::new(KindProgress::default())),
            recent: VecDeque::new(),
            counts_dirty: BTreeSet::new(),
            #[cfg(test)]
            source_root_reads: 0,
        }
    }

    fn has_uncounted_changes(&self) -> bool {
        !self.pending.is_empty()
            || self
                .incremental_folders
                .as_ref()
                .is_some_and(|folders| !folders.is_empty())
    }

    fn targets(&self) -> &[Target] {
        self.backend.targets(&self.settings)
    }
    fn start_count(&mut self, context: &Context, only: Option<Uuid>) {
        self.review_at = context.conditions.wall_ms();
        self.review_only = only;
        self.folder_counts
            .retain(|(_, id), _| only.is_some_and(|only| only != *id));
        self.stage = Stage::Counting(CountPlan {
            cursor: 0,
            pending: VecDeque::new(),
            end: false,
            has_candidate: false,
        });
    }

    fn reset(
        &mut self,
        context: &Context,
        latest: Arc<SettingsSnapshot>,
        db: &IdlePrepareDb,
    ) -> Result<(), Failure> {
        if db.ensure_counts_scope(
            self.kind,
            &SettingsSnapshot::counts_signature(self.backend.targets(&latest)),
        )? || self.backend.targets(&latest) != self.targets()
        {
            let mut progress = self.progress.lock().unwrap();
            progress.counts.clear();
            progress.targets = self.backend.targets(&latest).to_vec();
            progress.unknown_completed = !self.backend.counts_known();
        }
        self.settings = latest;
        self.incremental.clear();
        self.incremental_folders = None;
        self.missing.clear();
        self.backend.reset_review();
        self.pending = Changes::default();
        self.counts_dirty.clear();
        self.start_count(context, None);
        Ok(())
    }

    fn favorite_list_state(&self, context: &Context, id: Uuid) -> (ListState, bool) {
        let (state, full) = self
            .targets()
            .iter()
            .find(|t| t.id == id)
            .map_or((ListState::Missing, false), |t| {
                (context.list_state)(&t.root)
            });
        (state, full || matches!(self.pending, Changes::Full))
    }

    fn publish_counts(
        &self,
        context: &Context,
        db: &IdlePrepareDb,
        id: Uuid,
        count: Counts,
    ) -> Result<(), Failure> {
        let (state, full_pending) = self.favorite_list_state(context, id);
        // The next find_step consumes Full and restarts the traversal. Keep
        // the previous snapshot until then, even if the list is Building.
        if full_pending {
            return Ok(());
        }
        match state {
            ListState::Ready => {
                let known = self.backend.counts_known();
                if known {
                    db.save_counts(id, self.kind, count)?;
                } else {
                    db.clear_counts(id, self.kind)?;
                }
                let mut progress = self.progress.lock().unwrap();
                progress.unknown_completed = !known;
                progress.counts.insert(id, count);
            }
            ListState::Building => {
                db.clear_counts(id, self.kind)?;
                self.progress.lock().unwrap().counts.remove(&id);
            }
            ListState::Missing => {}
        }
        Ok(())
    }

    fn target_id(&self, row: &Row) -> Option<Uuid> {
        target_for(self.targets(), row, self.review_at).map(|t| t.id)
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

    fn skipped(&self, db: &IdlePrepareDb, row: &Row) -> Result<bool, Failure> {
        match Self::stamp(row) {
            Some(stamp) => Ok(db.is_skipped(self.kind, &stamp)?),
            None => Ok(false),
        }
    }

    fn count_for(&self, id: Uuid, at: i64) -> Counts {
        let (target, completed) = self
            .folder_counts
            .iter()
            .filter(|((_, favorite), _)| *favorite == id)
            .fold((0, 0), |(target, completed), (_, (t, c))| {
                (target + t, completed + c)
            });
        Counts {
            target,
            completed,
            counted_at_ms: at,
        }
    }

    fn replace_folder(
        &mut self,
        key: &str,
        counts: BTreeMap<Uuid, (i64, i64)>,
        only: Option<Uuid>,
    ) {
        // A folder can contain the file that replaced another favorite's root.
        // Replace each favorite's share independently, including deleted rows.
        let previous: Vec<_> = self
            .folder_counts
            .range((key.to_owned(), Uuid::nil())..)
            .take_while(|((folder, _), _)| folder == key)
            .filter(|((_, id), _)| only.is_none_or(|only| only == *id))
            .map(|((_, id), _)| *id)
            .collect();
        for id in previous {
            self.folder_counts.remove(&(key.to_owned(), id));
            self.counts_dirty.insert(id);
        }
        for (id, count) in counts {
            self.folder_counts.insert((key.to_owned(), id), count);
            self.counts_dirty.insert(id);
        }
    }

    // Count a folder in one read unit. Only rows needed by the current page or
    // notification are retained; even a large directory is streamed otherwise.
    fn scan_folder(
        &mut self,
        context: &Context,
        folder: FolderLookup<'_>,
        only: Option<Uuid>,
        wanted: &BTreeSet<String>,
        db: &IdlePrepareDb,
    ) -> Result<Read<Option<FolderScan>>, Failure> {
        let mut scan = FolderScan::default();
        let mut folder_check = None;
        let mut bad = false;
        let oldest = self.cutoff_for(only);
        let visit = |row: Row, unknown| {
            let Some(id) = self
                .target_id(&row)
                .filter(|id| only.is_none_or(|only| only == *id))
            else {
                return Ok(true);
            };
            scan.key.get_or_insert_with(|| row.folder_key().to_owned());
            if folder_check.is_none() && !bad {
                match self.backend.open_folder(&row, unknown, &self.settings)? {
                    Read::Ready(folder) => folder_check = Some(folder),
                    Read::Bad => bad = true,
                    Read::Cancelled => return Ok(false),
                }
            }
            let done = if bad {
                false
            } else {
                match self
                    .backend
                    .row_complete(folder_check.as_mut().unwrap(), &row)?
                {
                    Read::Ready(done) => done,
                    Read::Cancelled => return Ok(false),
                    Read::Bad => {
                        bad = true;
                        folder_check = None;
                        for count in scan.counts.values_mut() {
                            count.1 = 0;
                        }
                        for item in scan.checked.values_mut() {
                            item.check = Some(Check::Skipped);
                        }
                        scan.has_candidate = false;
                        false
                    }
                }
            };
            let check = if bad {
                Check::Skipped
            } else {
                self.check(done, &row, db)?
            };
            let count = scan.counts.entry(id).or_default();
            count.0 += 1;
            if done {
                count.1 += 1;
            }
            if check == Check::Needed && !self.missing.contains_key(&id) {
                scan.has_candidate = true;
            }
            if wanted.contains(&row.key) {
                scan.checked.insert(
                    row.key.clone(),
                    CheckedRow {
                        row,
                        check: Some(check),
                    },
                );
            }
            Ok(true)
        };
        let result = match folder {
            FolderLookup::Id(id) => context.reader.visit_folder(id, oldest, visit)?,
            FolderLookup::Key(key) => context.reader.visit_folder_by_key(key, oldest, visit)?,
        };
        Ok(match result {
            None => Read::Ready(None),
            Some(false) => Read::Cancelled,
            Some(true) => Read::Ready(Some(scan)),
        })
    }

    fn count_step(
        &mut self,
        context: &Context,
        mut plan: CountPlan,
        db: &IdlePrepareDb,
    ) -> Result<Search<Candidate<B::Admission>>, Failure> {
        if plan.cursor == 0 && plan.pending.is_empty() && !plan.end {
            self.review_at = context.conditions.wall_ms();
        }
        if let Some(&folder) = plan.pending.front() {
            match self.scan_folder(
                context,
                FolderLookup::Id(folder),
                self.review_only,
                &BTreeSet::new(),
                db,
            )? {
                Read::Ready(None) => {
                    self.stage = Stage::NotReady;
                    return Ok(Search::Exhausted);
                }
                Read::Cancelled => {} // invalidated catalog: retry the same unit after the hold
                Read::Ready(Some(scan)) => {
                    plan.pending.pop_front();
                    if let Some(key) = scan.key {
                        self.replace_folder(&key, scan.counts, self.review_only);
                    }
                    plan.has_candidate |= scan.has_candidate;
                }
                Read::Bad => unreachable!(),
            }
        } else if !plan.end {
            let Some(rows) = context.reader.folder_page(plan.cursor)? else {
                self.stage = Stage::NotReady;
                return Ok(Search::Exhausted);
            };
            plan.end = rows.len() < PAGE;
            if let Some(&last) = rows.last() {
                plan.cursor = last;
            }
            plan.pending.extend(rows);
        } else {
            let at = context.conditions.wall_ms();
            for target in self
                .targets()
                .iter()
                .filter(|t| self.review_only.is_none_or(|id| id == t.id))
            {
                self.publish_counts(context, db, target.id, self.count_for(target.id, at))?;
            }
            self.counts_dirty.clear();
            self.stage = if plan.has_candidate {
                Stage::Building(BuildPlan {
                    cursor: None,
                    page: VecDeque::new(),
                    end: false,
                    recount: None,
                })
            } else {
                Stage::Done
            };
            if matches!(self.stage, Stage::Done)
                && self.pending.is_empty()
                && self.missing.is_empty()
            {
                self.backend.finish_review();
                return Ok(Search::Exhausted);
            }
            return Ok(Search::More);
        }
        self.stage = Stage::Counting(plan);
        Ok(Search::More)
    }

    fn cutoff_for(&self, only: Option<Uuid>) -> i64 {
        self.targets()
            .iter()
            .filter(|t| only.is_none_or(|id| id == t.id))
            .map(|t| cutoff(self.review_at, t.range))
            .min()
            .unwrap_or(i64::MIN)
    }

    fn review_cutoff(&self) -> i64 {
        self.cutoff_for(self.review_only)
    }

    fn apply_changes(&mut self, context: &Context, db: &IdlePrepareDb) -> Result<(), Failure> {
        match &self.pending {
            Changes::Full => self.reset(context, context.shared_settings.latest(), db)?,
            Changes::Paths(paths) => {
                self.incremental
                    .retain(|item| !paths.contains_key(&item.row.key));
            }
        }
        Ok(())
    }

    fn group_changes(&mut self, context: &Context) {
        if matches!(self.stage, Stage::Done) {
            self.review_at = context.conditions.wall_ms();
        }
        let Changes::Paths(paths) = std::mem::take(&mut self.pending) else {
            unreachable!()
        };
        let folders = self.incremental_folders.get_or_insert_with(BTreeMap::new);
        for (key, scope) in paths {
            if scope == Scope::Folder {
                folders.entry(key.clone()).or_default();
                // The exact key is separate from descendants: siblings can sort
                // between the key and the first slash (e.g. "folder-old").
                let descendants =
                    (format!("{key}/"), Uuid::nil())..(format!("{key}0"), Uuid::nil());
                for ((folder, _), _) in self.folder_counts.range(descendants) {
                    folders.entry(folder.clone()).or_default();
                }
            }
            if let Some((parent, _)) = key.rsplit_once('/') {
                folders.entry(parent.to_owned()).or_default().insert(key);
            }
        }
    }

    fn incremental_step(
        &mut self,
        context: &Context,
        db: &IdlePrepareDb,
    ) -> Result<Option<Search<Candidate<B::Admission>>>, Failure> {
        // Some(empty) means a batch has finished counting and gets one
        // opportunity to create (or advance the review) before the next batch.
        // After that opportunity, even a retained candidate must yield to counts.
        if self
            .incremental_folders
            .as_ref()
            .is_none_or(BTreeMap::is_empty)
            && !self.pending.is_empty()
        {
            let Changes::Paths(paths) = &self.pending else {
                unreachable!()
            };
            // Queued candidates are unconsumed notified keys too. apply_changes
            // already removed exact duplicates from the queue.
            if paths.len() + self.incremental.len() > super::inventory::LIMIT {
                self.reset(context, context.shared_settings.latest(), db)?;
                return Ok(Some(Search::More));
            }
            if self.incremental_folders.is_none() {
                self.group_changes(context);
            }
        }
        if let Some((folder, keys)) = self
            .incremental_folders
            .as_ref()
            .and_then(BTreeMap::first_key_value)
        {
            let folder = folder.clone();
            let mut keys = keys.clone();
            // Revalidate queued work in this folder against the very same count.
            keys.extend(
                self.incremental
                    .iter()
                    .filter(|item| item.row.folder_key() == folder)
                    .map(|item| item.row.key.clone()),
            );
            let mut wanted = keys.clone();
            if let Stage::Building(plan) = &self.stage {
                wanted.extend(
                    plan.page
                        .iter()
                        .filter(|item| item.row.folder_key() == folder)
                        .map(|item| item.row.key.clone()),
                );
            }
            match self.scan_folder(context, FolderLookup::Key(&folder), None, &wanted, db)? {
                Read::Ready(None) => {
                    self.stage = Stage::NotReady;
                    self.incremental_folders = None;
                    self.incremental.clear();
                    return Ok(Some(Search::Exhausted));
                }
                Read::Cancelled => {}
                Read::Ready(Some(mut scan)) => {
                    self.incremental_folders.as_mut().unwrap().remove(&folder);
                    self.replace_folder(&folder, scan.counts, None);
                    self.incremental
                        .retain(|item| item.row.folder_key() != folder);
                    for key in wanted {
                        let item = scan.checked.remove(&key);
                        self.update_review_row(
                            &key,
                            item.as_ref().map(|r| &r.row),
                            item.as_ref().and_then(|r| r.check),
                        );
                        if keys.contains(&key)
                            && let Some(item) = item
                            && item.check == Some(Check::Needed)
                            && self.eligible(&item.row, None)
                        {
                            self.incremental.push_back(item);
                        }
                    }
                    if self.incremental_folders.as_ref().unwrap().is_empty() {
                        self.save_progress(context, db)?;
                    }
                }
                Read::Bad => unreachable!(),
            }
            return Ok(Some(Search::More));
        }
        // The scan publishes the new targets before any candidates start.
        while let Some(item) = self.incremental.pop_front() {
            if !self.eligible(&item.row, None) {
                continue;
            }
            match item.check {
                Some(Check::Needed) => {
                    let candidate = Candidate {
                        row: item.row.clone(),
                        favorite: self.target_id(&item.row).unwrap(),
                        source: Source::Incremental,
                        admission: self.backend.admission(),
                    };
                    self.incremental.push_front(item);
                    self.incremental_folders = None;
                    return Ok(Some(Search::Found(candidate)));
                }
                Some(check @ (Check::Complete | Check::Skipped)) => {
                    self.update_review_row(&item.row.key, Some(&item.row), Some(check));
                }
                None => {
                    // A hold may have let the manual creator change the folder.
                    // Recount rather than add a completed item twice.
                    self.incremental_folders
                        .get_or_insert_with(BTreeMap::new)
                        .entry(item.row.folder_key().to_owned())
                        .or_default()
                        .insert(item.row.key.clone());
                    return Ok(Some(Search::More));
                }
            }
        }
        if self.incremental_folders.take().is_some() {
            self.save_progress(context, db)?;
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

    fn check(&self, done: bool, row: &Row, db: &IdlePrepareDb) -> Result<Check, Failure> {
        if done {
            Ok(Check::Complete)
        } else if self.skipped(db, row)? {
            Ok(Check::Skipped)
        } else {
            Ok(Check::Needed)
        }
    }

    fn build_step(
        &mut self,
        context: &Context,
        mut plan: BuildPlan,
        db: &IdlePrepareDb,
    ) -> Result<Search<Candidate<B::Admission>>, Failure> {
        while plan.page.front().is_some_and(|r| {
            matches!(r.check, Some(Check::Complete | Check::Skipped))
                || !self.eligible(&r.row, self.review_only)
                || self.backend.folder_failed(r.row.folder())
        }) {
            plan.page.pop_front();
        }
        if let Some(first) = plan.page.front() {
            if first.check == Some(Check::Needed) {
                let item = Candidate {
                    row: first.row.clone(),
                    favorite: self.target_id(&first.row).unwrap(),
                    source: Source::Review,
                    admission: self.backend.admission(),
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
            let read = self.backend.check_rows(&rows, &self.settings)?;
            if !matches!(read, Read::Cancelled) {
                let mut checked = match read {
                    Read::Ready(done) => Some(done.into_iter()),
                    Read::Bad => None,
                    Read::Cancelled => unreachable!(),
                };
                for item in plan
                    .page
                    .iter_mut()
                    .filter(|r| r.row.folder_id == folder && r.check.is_none())
                {
                    item.check = Some(match &mut checked {
                        Some(done) => {
                            self.check(done.next().expect("one result per row"), &item.row, db)?
                        }
                        None => Check::Skipped,
                    });
                }
            }
        } else if !plan.end {
            let oldest = self.review_cutoff();
            let Some(rows) = context.reader.newest_page(plan.cursor, oldest)? else {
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
            let recount = plan.recount.get_or_insert_with(|| {
                self.folder_counts
                    .iter()
                    .filter(|((_, id), (target, completed))| {
                        self.review_only.is_none_or(|only| only == *id)
                            && !self.missing.contains_key(id)
                            && completed < target
                    })
                    .map(|((folder, _), _)| folder.clone())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect()
            });
            // An incremental scan may have finished a queued folder in the meantime.
            while recount.front().is_some_and(|folder| {
                !self
                    .folder_counts
                    .range((folder.clone(), Uuid::nil())..)
                    .take_while(|((key, _), _)| key == folder)
                    .any(|((_, id), (target, completed))| {
                        self.review_only.is_none_or(|only| only == *id)
                            && !self.missing.contains_key(id)
                            && completed < target
                    })
            }) {
                recount.pop_front();
            }
            if let Some(folder) = recount.front().cloned() {
                match self.scan_folder(
                    context,
                    FolderLookup::Key(&folder),
                    self.review_only,
                    &BTreeSet::new(),
                    db,
                )? {
                    Read::Ready(None) => {
                        self.stage = Stage::NotReady;
                        return Ok(Search::Exhausted);
                    }
                    Read::Cancelled => {}
                    Read::Ready(Some(scan)) => {
                        recount.pop_front();
                        self.replace_folder(&folder, scan.counts, self.review_only);
                    }
                    Read::Bad => unreachable!(),
                }
            } else {
                for target in self.targets().iter().filter(|t| {
                    self.review_only.is_none_or(|id| id == t.id)
                        && (!self.missing.contains_key(&t.id) || self.counts_dirty.contains(&t.id))
                }) {
                    self.publish_counts(
                        context,
                        db,
                        target.id,
                        self.count_for(target.id, context.conditions.wall_ms()),
                    )?;
                }
                self.counts_dirty.clear();
                self.stage = Stage::Done;
                return Ok(Search::More);
            }
        }
        self.stage = Stage::Building(plan);
        Ok(Search::More)
    }

    fn save_progress(&mut self, context: &Context, db: &IdlePrepareDb) -> Result<(), Failure> {
        let at = context.conditions.wall_ms();
        for id in std::mem::take(&mut self.counts_dirty) {
            self.publish_counts(context, db, id, self.count_for(id, at))?;
        }
        Ok(())
    }

    fn done_step(
        &mut self,
        context: &Context,
        db: &IdlePrepareDb,
    ) -> Result<Search<Candidate<B::Admission>>, Failure> {
        self.save_progress(context, db)?;
        self.backend.finish_review();
        let next = context.now + super::decision::CONDITION_INTERVAL;
        for item in self.missing.values_mut() {
            item.retry_at.get_or_insert(next);
        }
        if let Some((&id, item)) = self
            .missing
            .iter_mut()
            .find(|(_, m)| m.retry_at.is_some_and(|t| t <= context.now))
        {
            #[cfg(test)]
            {
                self.source_root_reads += 1;
            }
            if item.root.try_exists().unwrap_or(false) {
                self.missing.remove(&id);
                self.start_count(context, Some(id));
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

    fn consume(&mut self, candidate: &Candidate<B::Admission>) {
        match candidate.source {
            Source::Incremental => {
                self.incremental.pop_front();
            }
            Source::Review => {
                if let Stage::Building(plan) = &mut self.stage {
                    plan.page.pop_front();
                }
            }
        }
    }

    fn record_completed(
        &mut self,
        context: &Context,
        id: Uuid,
        folder: &str,
        created: bool,
        elapsed: Duration,
    ) {
        let can_publish = self.favorite_list_state(context, id) == (ListState::Ready, false);
        let mut delta = 0;
        if let Some((target, completed)) = self.folder_counts.get_mut(&(folder.to_owned(), id)) {
            delta = if *completed < *target { 1 } else { 0 };
            *completed += delta;
            self.counts_dirty.insert(id);
        }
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
        if can_publish && let Some(count) = progress.counts.get_mut(&id) {
            count.completed = (count.completed + delta).min(count.target);
        }
    }

    fn load_bookkeeping(&mut self, context: &Context, db: &IdlePrepareDb) -> Result<(), Failure> {
        db.ensure_counts_scope(
            self.kind,
            &SettingsSnapshot::counts_signature(self.targets()),
        )?;
        let mut counts = BTreeMap::new();
        for target in self.targets() {
            if (context.list_state)(&target.root).0 == ListState::Building {
                db.clear_counts(target.id, self.kind)?;
            } else if let Some(count) = db.counts(target.id, self.kind)? {
                counts.insert(target.id, count);
            }
        }
        let mut progress = self.progress.lock().unwrap();
        progress.counts = counts;
        progress.targets = self.targets().to_vec();
        progress.unknown_completed = !self.backend.counts_known();
        Ok(())
    }
    fn discard_checks(&mut self) {
        if let Stage::Building(plan) = &mut self.stage {
            for item in &mut plan.page {
                item.check = None;
            }
        }
        for item in &mut self.incremental {
            item.check = None;
        }
    }
    fn defer_changed_candidate(
        &self,
        search: Search<Candidate<B::Admission>>,
    ) -> Search<Candidate<B::Admission>> {
        if let Search::Found(candidate) = &search
            && let Changes::Paths(paths) = &self.pending
            && paths.iter().any(|(key, scope)| {
                key == &candidate.row.key
                    || (*scope == Scope::Folder && contains(key, &candidate.row.key))
            })
        {
            return Search::More;
        }
        search
    }

    fn find_step(
        &mut self,
        context: &Context,
        db: &mut IdlePrepareDb,
    ) -> Result<Search<Candidate<B::Admission>>, Failure> {
        self.apply_changes(context, db)?;
        if matches!(self.stage, Stage::NotReady) && !self.pending.is_empty() {
            self.start_count(context, None);
        }
        // Finish the counting snapshot before creating anything. Notifications
        // accumulated meanwhile take precedence when we enter the build stage.
        if !matches!(self.stage, Stage::Counting(_) | Stage::NotReady) {
            if let Some(search) = self.incremental_step(context, db)? {
                return Ok(self.defer_changed_candidate(search));
            }
        }
        match std::mem::replace(&mut self.stage, Stage::NotReady) {
            Stage::Counting(plan) => self.count_step(context, plan, db),
            Stage::Building(plan) => {
                let search = self.build_step(context, plan, db)?;
                Ok(self.defer_changed_candidate(search))
            }
            Stage::Done => {
                self.stage = Stage::Done;
                let search = self.done_step(context, db)?;
                if !self.pending.is_empty() {
                    Ok(Search::More)
                } else {
                    Ok(search)
                }
            }
            Stage::NotReady => Ok(Search::Exhausted),
        }
    }

    fn create_one(
        &mut self,
        context: &Context,
        candidate: &Candidate<B::Admission>,
        admission: &Admission,
        db: &mut IdlePrepareDb,
    ) -> Result<CreateOutcome, Failure> {
        let target = self
            .backend
            .targets(&self.settings)
            .iter()
            .find(|t| t.id == candidate.favorite);
        match self.backend.create(
            candidate,
            target,
            &context.shared_settings,
            admission,
            &context.conditions,
            db,
        )? {
            Creation::Outcome(outcome) => Ok(outcome),
            Creation::MissingDrive(root) => {
                self.missing.insert(
                    candidate.favorite,
                    Missing {
                        root,
                        retry_at: None,
                    },
                );
                Ok(CreateOutcome::Cancelled)
            }
        }
    }
    fn create(
        &mut self,
        context: &Context,
        candidate: Candidate<B::Admission>,
        admission: &Admission,
        db: &mut IdlePrepareDb,
    ) -> Result<CreateOutcome, Failure> {
        let started = Instant::now();
        let result = self.create_one(context, &candidate, admission, db)?;
        if matches!(
            result,
            CreateOutcome::ModelMissing | CreateOutcome::Interrupted
        ) {
            return Ok(result);
        }
        self.consume(&candidate);
        if candidate.source == Source::Incremental && matches!(result, CreateOutcome::Unreadable(_))
        {
            self.update_review_row(
                &candidate.row.key,
                Some(&candidate.row),
                Some(Check::Skipped),
            );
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
                context,
                candidate.favorite,
                candidate.row.folder_key(),
                matches!(result, CreateOutcome::Created),
                started.elapsed(),
            );
        }
        if candidate.source == Source::Incremental && self.incremental.is_empty() {
            self.save_progress(context, db)?;
        }
        Ok(result)
    }
}

/// Exactly one take fans the committed changes out.
/// Each destination is bounded independently and Full supersedes its paths.
fn distribute<'a>(
    inventory: &InventoryChanges,
    destinations: impl IntoIterator<Item = &'a mut Changes>,
) {
    let changes = inventory.take();
    let mut destinations = destinations.into_iter().peekable();
    while let Some(pending) = destinations.next() {
        if destinations.peek().is_none() {
            pending.merge(changes);
            break;
        }
        pending.merge(changes.clone());
    }
}

pub(crate) struct PrepareWork {
    context: Context,
    review: Review<Thumbnails>,
    auto_tags: Review<AutoTags>,
    captions: Review<Captions>,
    gpu: GpuGate,
    skipped: Arc<Mutex<usize>>,
}

impl PrepareWork {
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
        runtime: Arc<crate::ai::runtime::AiRuntimeInitOwner>,
    ) -> Self {
        let snapshot = settings.latest();
        let backend = Thumbnails::new(
            cache_dir.clone(),
            request_recheck.clone(),
            io.clone(),
            raw.clone(),
        );
        let captions = Review::new(
            Kind::Caption,
            Captions::new(
                data_dir.clone(),
                request_recheck.clone(),
                io.clone(),
                raw.clone(),
            ),
            snapshot.clone(),
        );
        let auto_tags = Review::new(
            Kind::AutoTag,
            AutoTags::new(data_dir.clone(), request_recheck, io, raw, runtime),
            snapshot.clone(),
        );
        let review = Review::new(Kind::Thumbnail, backend, snapshot);
        Self {
            context: Context {
                shared_settings: settings,
                inventory,
                list_state,
                conditions: Arc::from(conditions),
                reader: Reader::new(&data_dir),
                cache_dir,
                data_dir,
                now: Instant::now(),
            },
            review,
            auto_tags,
            captions,
            gpu: GpuGate::new(Box::new(NativeCounters::default())),
            skipped: Arc::new(Mutex::new(0)),
        }
    }

    pub(crate) fn progress(&self) -> ProgressReader {
        ProgressReader {
            kinds: BTreeMap::from([
                (Kind::Thumbnail, self.review.progress.clone()),
                (Kind::AutoTag, self.auto_tags.progress.clone()),
                (Kind::Caption, self.captions.progress.clone()),
            ]),
            skipped: self.skipped.clone(),
        }
    }

    pub(crate) fn set_derived_text_epoch(&mut self, epoch: Arc<std::sync::atomic::AtomicU64>) {
        self.captions.backend.set_epoch(epoch);
    }

    pub(crate) fn set_stopping(&mut self, flag: Arc<std::sync::atomic::AtomicBool>) {
        self.review.backend.stopping = flag.clone();
        self.auto_tags.backend.stopping = flag;
    }

    #[cfg(test)]
    fn source_reads(&self) -> usize {
        self.review.source_root_reads + self.review.backend.source_reads
    }
}

#[derive(Clone, Debug)]
pub(crate) enum PrepareCandidate {
    Thumbnail(Candidate<crate::catalog::CatalogAdmission>),
    AutoTag(Candidate<()>),
    Caption(Candidate<()>),
}
fn map_search<A, B>(search: Search<A>, wrap: impl FnOnce(A) -> B) -> Search<B> {
    match search {
        Search::More => Search::More,
        Search::Found(item) => Search::Found(wrap(item)),
        Search::Exhausted => Search::Exhausted,
        Search::MissingDrive(root) => Search::MissingDrive(root),
    }
}

impl Work for PrepareWork {
    type Candidate = PrepareCandidate;

    fn has_resources(&self) -> bool {
        self.auto_tags.backend.has_resources() || self.captions.backend.has_resources()
    }
    fn release_resources(&mut self) -> Result<(), Failure> {
        let tags = self.auto_tags.backend.release_resources();
        let captions = self.captions.backend.release_resources();
        tags.and(captions)
    }
    fn gpu_condition(
        &mut self,
        now: Instant,
        kind: Kind,
        retained: Option<Kind>,
        active: KindSet,
        previous: &GpuWait,
    ) -> GpuWait {
        let cpu = self.auto_tags.backend.cpu_only();
        if kind == Kind::AutoTag && cpu {
            // No sample was taken. Only the CPU tag kind can bypass the
            // existing GPU conditions; preserve the caption wait.
            let mut wait = previous.clone();
            wait.bypass = wait.bypass.union(KindSet::one(Kind::AutoTag));
            return wait;
        }
        self.gpu.check_for(
            now,
            retained,
            cpu,
            active,
            self.captions.backend.gpu_adapter(),
        )
    }
    fn interrupt_gpu(&mut self) {
        self.gpu.interrupt();
    }
    fn has_uncounted_changes(&self, kind: Kind) -> bool {
        match kind {
            Kind::Thumbnail => self.review.has_uncounted_changes(),
            Kind::AutoTag => self.auto_tags.has_uncounted_changes(),
            Kind::Caption => self.captions.has_uncounted_changes(),
        }
    }
    fn preparation(&self, kind: Kind) -> Option<Preparation> {
        match kind {
            Kind::Thumbnail => Some(Preparation::Ready),
            Kind::AutoTag => self.auto_tags.backend.preparation(),
            Kind::Caption => self.captions.backend.preparation(),
        }
    }
    fn prepare(&mut self, kind: Kind, cancel: &Admission) -> Result<Preparation, Failure> {
        Ok(match kind {
            Kind::Thumbnail => Preparation::Ready,
            Kind::AutoTag => self.auto_tags.backend.prepare_model(cancel.flag()),
            Kind::Caption => {
                let result = self
                    .captions
                    .backend
                    .prepare_model(cancel, &self.context.conditions);
                if !self.captions.backend.counts_known() {
                    self.captions.progress.lock().unwrap().unknown_completed = true;
                }
                result
            }
        })
    }

    fn load_bookkeeping(&mut self, db: &IdlePrepareDb) -> Result<(), Failure> {
        self.review.load_bookkeeping(&self.context, db)?;
        self.auto_tags.load_bookkeeping(&self.context, db)?;
        if !self.captions.targets().is_empty() {
            self.captions.load_bookkeeping(&self.context, db)?;
        }
        self.update_skipped_count(db)
    }

    fn update_skipped_count(&mut self, db: &IdlePrepareDb) -> Result<(), Failure> {
        let skipped = db.skipped_count()?;
        *self.skipped.lock().unwrap() = skipped;
        Ok(())
    }

    fn observe(&mut self, _: &Policy, now: Instant) -> Observation {
        self.context.now = now;
        let latest = self.context.shared_settings.latest();
        observe(
            self.context.conditions.as_ref(),
            now,
            latest.quiet,
            latest.min_free_bytes,
            &self.context.cache_dir,
            &self.context.data_dir,
        )
    }

    fn reset_plan(&mut self, kinds: KindSet, db: &mut IdlePrepareDb) -> Result<(), Failure> {
        let latest = self.context.shared_settings.latest();
        for kind in kinds.iter() {
            match kind {
                Kind::Thumbnail => self.review.reset(&self.context, latest.clone(), db)?,
                Kind::AutoTag => self.auto_tags.reset(&self.context, latest.clone(), db)?,
                Kind::Caption => {
                    if !latest.caption_targets.is_empty() || !self.captions.targets().is_empty() {
                        self.captions.reset(&self.context, latest.clone(), db)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn discard_checks(&mut self) {
        self.review.discard_checks();
        self.auto_tags.discard_checks();
        self.captions.discard_checks();
    }

    fn forget_models(&mut self, kinds: KindSet) {
        if kinds.contains(Kind::AutoTag) {
            self.auto_tags.backend.forget_model();
        }
        if kinds.contains(Kind::Caption) {
            self.captions.backend.forget_model();
        }
    }
    fn find_step(
        &mut self,
        kind: Kind,
        db: &mut IdlePrepareDb,
    ) -> Result<Search<Self::Candidate>, Failure> {
        if self.captions.targets().is_empty() {
            distribute(
                &self.context.inventory,
                [&mut self.review.pending, &mut self.auto_tags.pending],
            );
        } else {
            distribute(
                &self.context.inventory,
                [
                    &mut self.review.pending,
                    &mut self.auto_tags.pending,
                    &mut self.captions.pending,
                ],
            );
        }
        match kind {
            Kind::Thumbnail => self
                .review
                .find_step(&self.context, db)
                .map(|result| map_search(result, PrepareCandidate::Thumbnail)),
            Kind::AutoTag => self
                .auto_tags
                .find_step(&self.context, db)
                .map(|result| map_search(result, PrepareCandidate::AutoTag)),
            Kind::Caption => {
                if self.captions.targets().is_empty() {
                    Ok(Search::Exhausted)
                } else {
                    self.captions
                        .find_step(&self.context, db)
                        .map(|result| map_search(result, PrepareCandidate::Caption))
                }
            }
        }
    }

    fn create(
        &mut self,
        kind: Kind,
        candidate: Self::Candidate,
        cancel: &Admission,
        db: &mut IdlePrepareDb,
    ) -> Result<CreateOutcome, Failure> {
        match (kind, candidate) {
            (Kind::Thumbnail, PrepareCandidate::Thumbnail(candidate)) => {
                self.review.create(&self.context, candidate, cancel, db)
            }
            (Kind::AutoTag, PrepareCandidate::AutoTag(candidate)) => {
                self.auto_tags.create(&self.context, candidate, cancel, db)
            }
            (Kind::Caption, PrepareCandidate::Caption(candidate)) => {
                self.captions.create(&self.context, candidate, cancel, db)
            }
            _ => unreachable!("candidate belongs to admitted kind"),
        }
    }
}

pub(super) fn prepare_source(
    row: &Row,
    target: Option<&Target>,
    request: &RequestRecheck,
    cancelled: impl Fn() -> bool,
    mut read: impl FnMut(Option<&Path>),
) -> Result<(PathBuf, ItemStamp, i64), Creation> {
    read(None);
    let recorded = row.source_path();
    let restored = crate::path_key::ExistingPathCasingCache::default().restore(&recorded);
    let spelling_known =
        restored.is_some() || (row.real_folder.is_some() && row.real_name.is_some());
    let path = restored.unwrap_or(recorded);
    read(Some(&path));
    let metadata = metadata_stamp(&path);
    if cancelled() {
        return Err(Creation::Outcome(CreateOutcome::Cancelled));
    }
    let (stamp, mtime) = match metadata {
        Ok(value) => value,
        Err(error) => {
            if missing_path(&error) {
                if spelling_known {
                    request(path.clone());
                }
                if let Some(target) = target {
                    read(None);
                    if source_root_missing(&target.root) {
                        return Err(Creation::MissingDrive(target.root.clone()));
                    }
                }
            } else {
                crate::logger::log(format!("idle_prepare: image metadata {path:?}: {error}"));
            }
            return Err(Creation::Outcome(CreateOutcome::Cancelled));
        }
    };
    if row.body_stamp() != Some((stamp.body_mtime_ms, stamp.body_size))
        || row.real_name.as_deref() != path.file_name().and_then(|name| name.to_str())
    {
        request(path.clone());
    }
    Ok((path, stamp, mtime))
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

pub(super) fn missing_path(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotFound
        || matches!(
            error.raw_os_error(),
            Some(15 | 21 | 53 | 55 | 67 | 1167 | 1231)
        )
}

pub(super) fn source_root_missing(root: &Path) -> bool {
    match root.try_exists() {
        Ok(exists) => !exists,
        Err(error) if missing_path(&error) => true,
        Err(error) => {
            crate::logger::log(format!("idle_prepare: source root {root:?}: {error}"));
            false
        }
    }
}

#[cfg(test)]
mod tests;
