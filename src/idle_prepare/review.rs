//! Kind-independent bounded review, inventory delivery and progress.
use super::auto_tags::AutoTags;
use super::captions::Captions;
use super::db::{Counts, IdlePrepareDb, ItemStamp};
#[cfg(test)]
use super::decision::WaitReason;
use super::decision::{Failure, GpuWait, Kind, KindSet, Observation, Policy};
use super::gpu::{GpuGate, NativeCounters};
use super::inventory::{Changes, InventoryChanges, ListState};
use super::list::{PAGE, Reader, Row};
use super::observations::{Conditions, observe};
use super::owner::{Admission, CreateOutcome, Preparation, Search, Work};
use super::thumbnails::{SettingsSnapshot, SharedSettings, Target, Thumbnails, cutoff};
use crate::io_semaphore::GlobalIoSemaphore;
use crate::metadata_ownership::{contains, root_key};
use std::collections::{BTreeMap, VecDeque};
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
    incremental: Option<CheckedRow>,
    missing: BTreeMap<Uuid, Missing>,
    progress: Arc<Mutex<KindProgress>>,
    recent: VecDeque<Duration>,
    counts_dirty: bool,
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
            incremental: None,
            missing: BTreeMap::new(),
            progress: Arc::new(Mutex::new(KindProgress::default())),
            recent: VecDeque::new(),
            counts_dirty: false,
            #[cfg(test)]
            source_root_reads: 0,
        }
    }

    fn targets(&self) -> &[Target] {
        self.backend.targets(&self.settings)
    }
    fn start_count(&mut self, context: &Context, only: Option<Uuid>) {
        self.review_at = context.conditions.wall_ms();
        self.review_only = only;
        let counts = self
            .targets()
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
        self.incremental = None;
        self.missing.clear();
        self.backend.reset_review();
        self.pending = Changes::default();
        self.counts_dirty = false;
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

    fn count_step(
        &mut self,
        context: &Context,
        mut plan: CountPlan,
        db: &IdlePrepareDb,
    ) -> Result<Search<Candidate<B::Admission>>, Failure> {
        if plan.cursor == 0 && plan.pending.is_empty() && !plan.end {
            self.review_at = context.conditions.wall_ms();
        }
        let oldest = self.review_cutoff();
        if let Some(&folder) = plan.pending.front() {
            let mut folder_check = None;
            let mut bad = false;
            let mut counts = BTreeMap::<Uuid, (i64, i64)>::new();
            let mut has_candidate = false;
            let result = context
                .reader
                .visit_folder(folder, oldest, |row, unknown| {
                    if !self.eligible(&row, self.review_only) {
                        return Ok(true);
                    }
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
                                for count in counts.values_mut() {
                                    count.1 = 0;
                                }
                                has_candidate = false;
                                false
                            }
                        }
                    };
                    let count = counts.entry(self.target_id(&row).unwrap()).or_default();
                    count.0 += 1;
                    if done {
                        count.1 += 1;
                    } else if !bad && !self.skipped(db, &row)? {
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
            for (&id, count) in &mut plan.counts {
                count.counted_at_ms = at;
                self.publish_counts(context, db, id, *count)?;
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

    fn review_cutoff(&self) -> i64 {
        self.targets()
            .iter()
            .filter(|t| self.review_only.is_none_or(|id| id == t.id))
            .map(|t| cutoff(self.review_at, t.range))
            .min()
            .unwrap_or(i64::MIN)
    }

    fn apply_changes(&mut self, context: &Context, db: &IdlePrepareDb) -> Result<(), Failure> {
        match &self.pending {
            Changes::Full => self.reset(context, context.shared_settings.latest(), db)?,
            Changes::Paths(paths) => {
                if self
                    .incremental
                    .as_ref()
                    .is_some_and(|item| paths.contains_key(&item.row.key))
                {
                    self.incremental = None;
                }
            }
        }
        Ok(())
    }

    fn incremental_step(
        &mut self,
        context: &Context,
        db: &IdlePrepareDb,
    ) -> Result<Option<Search<Candidate<B::Admission>>>, Failure> {
        if let Some(mut item) = self.incremental.take() {
            if self.eligible(&item.row, None) {
                match item.check {
                    Some(Check::Needed) => {
                        let candidate = Candidate {
                            row: item.row.clone(),
                            favorite: self.target_id(&item.row).unwrap(),
                            source: Source::Incremental,
                            admission: self.backend.admission(),
                        };
                        self.incremental = Some(item);
                        return Ok(Some(Search::Found(candidate)));
                    }
                    Some(check @ (Check::Complete | Check::Skipped)) => {
                        self.update_review_row(&item.row.key, Some(&item.row), Some(check));
                    }
                    None => {
                        item.check = match self
                            .backend
                            .check_rows(std::slice::from_ref(&item.row), &self.settings)?
                        {
                            Read::Ready(done) => Some(self.check(done[0], &item.row, db)?),
                            Read::Bad => Some(Check::Skipped),
                            Read::Cancelled => None,
                        };
                        self.incremental = Some(item);
                        return Ok(Some(Search::More));
                    }
                }
            }
        }
        if let Changes::Paths(paths) = &mut self.pending
            && let Some((key, _)) = paths.pop_first()
        {
            if matches!(self.stage, Stage::Done) {
                // An arrival can wake a review that finished days ago. Use
                // the start of this incremental review for its date range.
                self.review_at = context.conditions.wall_ms();
            }
            // An actual image can arrive as a Folder scope when it replaced a
            // directory. Look up every exact key, never descend the folder.
            let row = context.reader.by_key(&key)?;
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

    fn check(&self, done: bool, row: &Row, db: &IdlePrepareDb) -> Result<Check, Failure> {
        if done {
            Ok(Check::Complete)
        } else if self.skipped(db, row)? {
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
        context: &Context,
        mut plan: BuildPlan,
        db: &IdlePrepareDb,
    ) -> Result<Search<Candidate<B::Admission>>, Failure> {
        while plan.page.front().is_some_and(|r| {
            matches!(r.check, Some(Check::Complete | Check::Skipped))
                || !self.eligible(&r.row, self.review_only)
                || self.backend.folder_failed(r.row.folder())
        }) {
            let row = plan.page.pop_front().unwrap();
            if self.eligible(&row.row, self.review_only) {
                Self::count_build(
                    &mut plan,
                    self.target_id(&row.row).unwrap(),
                    row.check == Some(Check::Complete)
                        && !self.backend.folder_failed(row.row.folder()),
                );
            }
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
            // Use the completed build traversal's counts. This also includes
            // items the manual creator finished while a hold was in effect.
            let now = context.conditions.wall_ms();
            if self.counts_dirty {
                let counts = self.progress.lock().unwrap().counts.clone();
                for (id, count) in counts {
                    if !plan.counts.contains_key(&id) || self.missing.contains_key(&id) {
                        self.publish_counts(context, db, id, count)?;
                    }
                }
            }
            for (id, mut count) in plan.counts {
                if !self.missing.contains_key(&id) {
                    count.counted_at_ms = now;
                    self.publish_counts(context, db, id, count)?;
                }
            }
            self.counts_dirty = false;
            self.stage = Stage::Done;
            return Ok(Search::More);
        }
        self.stage = Stage::Building(plan);
        Ok(Search::More)
    }

    fn save_progress(&mut self, context: &Context, db: &IdlePrepareDb) -> Result<(), Failure> {
        if self.counts_dirty {
            let counts = self.progress.lock().unwrap().counts.clone();
            for (id, count) in counts {
                self.publish_counts(context, db, id, count)?;
            }
            self.counts_dirty = false;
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
                self.incremental.take();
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
        source: Source,
        created: bool,
        elapsed: Duration,
    ) {
        let can_increment = source == Source::Review
            && self.favorite_list_state(context, id) == (ListState::Ready, false);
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
        if let Some(item) = &mut self.incremental {
            item.check = None;
        }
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
                return Ok(search);
            }
        }
        match std::mem::replace(&mut self.stage, Stage::NotReady) {
            Stage::Counting(plan) => self.count_step(context, plan, db),
            Stage::Building(plan) => self.build_step(context, plan, db),
            Stage::Done => {
                self.stage = Stage::Done;
                self.done_step(context, db)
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
                context,
                candidate.favorite,
                candidate.source,
                matches!(result, CreateOutcome::Created),
                started.elapsed(),
            );
        }
        Ok(result)
    }
}

/// Exactly one take frees the recheck slot and fans the committed changes out.
/// Each destination is bounded independently and Full supersedes its paths.
fn distribute<'a>(
    inventory: &InventoryChanges,
    destinations: impl IntoIterator<Item = &'a mut Changes>,
) {
    let (changes, _) = inventory.take();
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
