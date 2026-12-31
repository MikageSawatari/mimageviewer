//! Place worker; immutable routing sinks connect it to item and similar indexes.
use crate::{
    file_list_db::FileListDb,
    file_list_places::{Place, WalkRoot},
    file_list_scan::{ChangeResult, ScanSession, apply_change_cancellable},
    io_semaphore::GlobalIoSemaphore,
    metadata_ownership::{OwnedRange, contains, overlaps, root_key},
    path_key::ExistingPathCasingCache,
    search_walker::{FsWalkerIo, WalkerIo},
    search_watcher::{ChangeKind, DebouncedChange, FsWatcher, OVERFLOW_MARKER_PATH},
};
use crossbeam_channel::{Receiver, Sender};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WalkOutcome {
    Complete,
    Incomplete,
    Cancelled,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PlaceEvent {
    /// Changes before Ready are covered by the full check after Ready.
    WatchReady,
    Initial {
        range: OwnedRange,
        walk: bool,
        available: bool,
    },
    WatchUnavailable(String),
    Change {
        path: PathBuf,
        kind: ChangeKind,
        from_watch: bool,
    },
    /// Consumers apply the single change first, then compare this range.
    FolderChange {
        path: PathBuf,
        kind: ChangeKind,
        from_watch: bool,
        range: OwnedRange,
    },
    Overflow,
    WalkStarted(OwnedRange),
    RangeFinished {
        range: OwnedRange,
        origins: Vec<crate::file_list_scan::OriginSnapshot>,
    },
    PartialFinished(OwnedRange),
    WalkProgress {
        path: PathBuf,
        origins: Vec<crate::file_list_scan::OriginSnapshot>,
    },
    WriteFailed {
        place: PathBuf,
        error: String,
    },
}
pub(crate) trait PlaceSink: Send {
    fn event(&mut self, event: PlaceEvent);
    fn list_initial(&mut self, _key: &str, _building: bool) {}
    fn list_finished(&mut self, _key: &str) {}
    fn inventory_changed(&mut self, _changes: crate::idle_prepare::inventory::Changes) {}
    fn stopped(&mut self) {}
}
impl<T: PlaceSink + ?Sized> PlaceSink for Box<T> {
    fn event(&mut self, event: PlaceEvent) {
        (**self).event(event);
    }
    fn list_initial(&mut self, key: &str, building: bool) {
        (**self).list_initial(key, building);
    }
    fn list_finished(&mut self, key: &str) {
        (**self).list_finished(key);
    }
    fn inventory_changed(&mut self, changes: crate::idle_prepare::inventory::Changes) {
        (**self).inventory_changed(changes);
    }
    fn stopped(&mut self) {
        (**self).stopped();
    }
}
pub(crate) trait WatchHandle: Send {
    fn stopped(&self) -> bool;
    fn watch_lost(&self) -> bool {
        false
    }
}
impl WatchHandle for FsWatcher {
    fn stopped(&self) -> bool {
        self.is_stopped()
    }
    fn watch_lost(&self) -> bool {
        FsWatcher::watch_lost(self)
    }
}
pub(crate) trait WatchFactory {
    fn start(
        &mut self,
        path: &Path,
        events: Sender<DebouncedChange>,
    ) -> Result<Box<dyn WatchHandle>, String>;
}
pub(crate) struct NativeWatch;
#[cfg(test)]
type WatchStartHook = Arc<dyn Fn() + Send + Sync>;
#[cfg(test)]
fn watch_start_hooks()
-> &'static std::sync::Mutex<std::collections::HashMap<String, WatchStartHook>> {
    static HOOKS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, WatchStartHook>>,
    > = std::sync::OnceLock::new();
    HOOKS.get_or_init(Default::default)
}
#[cfg(test)]
pub(crate) fn set_watch_start_hook(path: &Path, hook: WatchStartHook) {
    watch_start_hooks()
        .lock()
        .unwrap()
        .insert(root_key(path), hook);
}
#[cfg(test)]
fn watch_ready_hooks()
-> &'static std::sync::Mutex<std::collections::HashMap<String, WatchStartHook>> {
    static HOOKS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, WatchStartHook>>,
    > = std::sync::OnceLock::new();
    HOOKS.get_or_init(Default::default)
}
#[cfg(test)]
pub(crate) fn set_watch_ready_hook(path: &Path, hook: WatchStartHook) {
    watch_ready_hooks()
        .lock()
        .unwrap()
        .insert(root_key(path), hook);
}
impl WatchFactory for NativeWatch {
    fn start(
        &mut self,
        path: &Path,
        events: Sender<DebouncedChange>,
    ) -> Result<Box<dyn WatchHandle>, String> {
        #[cfg(test)]
        {
            let hook = watch_start_hooks().lock().unwrap().remove(&root_key(path));
            if let Some(hook) = hook {
                hook();
            }
        }
        FsWatcher::start(uuid::Uuid::nil(), path, events)
            .map(|w| Box::new(w) as Box<dyn WatchHandle>)
            .map_err(|e| e.to_string())
    }
}
pub(crate) trait Clock {
    fn now(&self) -> Duration;
}
struct Monotonic(Instant);
impl Clock for Monotonic {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
}

#[derive(Clone)]
pub(crate) struct ListPlan {
    pub place: Place,
    pub roots: Vec<WalkRoot>,
    pub fingerprint: String,
}
pub(crate) enum Startup {
    Check,
    SkipMatching,
}
pub(crate) struct PlaceConfig {
    pub watch: Place,
    pub lists: Vec<ListPlan>,
    pub common_excluded: Vec<PathBuf>,
    pub startup: Startup,
}
fn unavailable_lists(config: &mut PlaceConfig) -> Vec<OwnedRange> {
    std::mem::take(&mut config.lists)
        .into_iter()
        .map(|p| OwnedRange {
            root: p.place.root,
            exclusions: p.place.excluded_roots,
        })
        .collect()
}
pub(crate) enum Command {
    Start(Vec<(String, String)>),
    Full,
    Walk(PathBuf),
    Recheck(PathBuf),
    RecheckBody(crate::idle_prepare::inventory::BodyRecheck),
    Stop,
    #[cfg(test)]
    Pulse,
}
enum Phase {
    Held,
    Running,
    Stopped,
}
enum WatchState {
    Active(Box<dyn WatchHandle>),
    Repairing(Box<dyn WatchHandle>),
    Offline {
        attempt: usize,
        next: Option<Duration>,
    },
}
const RETRIES: [u64; 5] = [1, 2, 4, 8, 16];
const HEALTH: Duration = Duration::from_secs(1);

enum WorkKind {
    Full { all: bool },
    Partial(OwnedRange),
}
enum WorkState<'a> {
    Queued(Vec<WalkRoot>),
    Walking(ScanSession<'a>),
}
struct Work<'a> {
    place: String,
    kind: WorkKind,
    state: WorkState<'a>,
}
impl Work<'_> {
    fn ranges(&self) -> Vec<OwnedRange> {
        match &self.state {
            WorkState::Queued(roots) => roots.iter().map(|r| r.range.clone()).collect(),
            WorkState::Walking(session) => session
                .origin_snapshots()
                .into_iter()
                .map(|o| o.range)
                .collect(),
        }
    }
    /// A walk that has not started will read everything these ranges ask for.
    fn will_read(&self, place: &str, ranges: &[OwnedRange]) -> bool {
        self.place == place
            && matches!(self.state, WorkState::Queued(_))
            && covers_all(&self.ranges(), ranges)
    }
}
fn covers_all(outer: &[OwnedRange], inner: &[OwnedRange]) -> bool {
    inner
        .iter()
        .all(|r| outer.iter().any(|o| o.contains(&r.root)))
}
/// The worker owns immutable work ordering and each place's completion candidate.
struct Runtime<'a, F, C, I> {
    db: Option<&'a FileListDb>,
    config: PlaceConfig,
    unavailable: Vec<OwnedRange>,
    sink: Box<dyn PlaceSink + 'a>,
    factory: F,
    clock: C,
    io: I,
    phase: Phase,
    watch: WatchState,
    /// Partial walks in arrival order, then full walks.
    work: VecDeque<Work<'a>>,
    /// The last turn went to a partial walk; a waiting full walk is next.
    partial_turn: bool,
    last_progress: Duration,
    failed: HashSet<String>,
    marks: HashMap<String, String>,
    review_after_walk: HashSet<String>,
    events_tx: Sender<DebouncedChange>,
    casing: ExistingPathCasingCache,
    sem: Arc<GlobalIoSemaphore>,
    cancel: Arc<AtomicBool>,
}
impl<'a, F: WatchFactory, C: Clock, I: WalkerIo> Runtime<'a, F, C, I> {
    fn new(
        db: impl Into<Option<&'a FileListDb>>,
        config: PlaceConfig,
        sink: impl PlaceSink + 'a,
        mut factory: F,
        clock: C,
        io: I,
        events_tx: Sender<DebouncedChange>,
        control: (Arc<GlobalIoSemaphore>, Arc<AtomicBool>),
    ) -> Self {
        let db = db.into();
        let mut sink = guarded_sink(sink, control.1.clone());
        let watch = match factory.start(&config.watch.path, events_tx.clone()) {
            Ok(handle) => {
                sink.event(PlaceEvent::WatchReady);
                #[cfg(test)]
                {
                    let hook = watch_ready_hooks()
                        .lock()
                        .unwrap()
                        .remove(&root_key(&config.watch.path));
                    if let Some(hook) = hook {
                        hook();
                    }
                }

                WatchState::Active(handle)
            }
            Err(e) => {
                sink.event(PlaceEvent::WatchUnavailable(e));
                WatchState::Offline {
                    attempt: 0,
                    next: Some(clock.now() + Duration::from_secs(1)),
                }
            }
        };
        Self {
            db,
            config,
            unavailable: vec![],
            sink,
            factory,
            clock,
            io,
            phase: Phase::Held,
            watch,
            work: VecDeque::new(),
            partial_turn: false,
            last_progress: Duration::ZERO,
            failed: HashSet::new(),
            marks: HashMap::new(),
            review_after_walk: HashSet::new(),
            events_tx,
            casing: ExistingPathCasingCache::default(),
            sem: control.0,
            cancel: control.1,
        }
    }
    fn failure(&mut self, place: &Place, error: rusqlite::Error) {
        crate::log!("file_list[{}]: {error}", place.path.as_path());
        let db = self.db.expect("list database");
        if let Some(path) = db.path() {
            crate::file_list_db::mark_for_rebuild(path, &error);
        }
        if self.failed.insert(place.root.clone()) {
            self.sink.event(PlaceEvent::WriteFailed {
                place: place.path.clone(),
                error: error.to_string(),
            });
        }
        self.marks.remove(&place.root);
        for work in self.work.iter_mut().filter(|w| w.place == place.root) {
            if let WorkState::Walking(session) = &mut work.state {
                session.record_failure();
            }
        }
        if let Err(e) = db.clear_walked(&place.path) {
            crate::log!("file_list clearing mark: {e}");
            if let Some(path) = db.path() {
                crate::file_list_db::mark_for_rebuild(path, &e);
            }
        }
    }
    fn enqueue(&mut self, plan: &ListPlan, roots: Vec<WalkRoot>, kind: WorkKind) {
        if roots.is_empty() {
            return;
        }
        let work = Work {
            place: plan.place.root.clone(),
            kind,
            state: WorkState::Queued(roots),
        };
        // Only walks that have not started are merged, into the wider one. What
        // a running walk has read or will read is never taken into account.
        let ranges = work.ranges();
        if self.work.iter().any(|w| w.will_read(&work.place, &ranges)) {
            return;
        }
        match self
            .db
            .expect("list database")
            .walked(&plan.place.path)
            .and_then(|mark| {
                if let Some(mark) = mark {
                    self.marks.insert(plan.place.root.clone(), mark);
                }
                self.db
                    .expect("list database")
                    .clear_walked(&plan.place.path)
            }) {
            Ok(_) => {}
            Err(e) => {
                // The indexes already wait for this walk, so it still has to end.
                self.failure(&plan.place, e);
                self.finish_failed_work(&work);
                return;
            }
        }
        self.work.retain(|w| {
            w.place != work.place
                || !matches!(w.state, WorkState::Queued(_))
                || !covers_all(&ranges, &w.ranges())
        });
        if matches!(work.kind, WorkKind::Full { .. }) {
            for range in ranges {
                self.sink.event(PlaceEvent::WalkStarted(range));
            }
            self.work.push_back(work);
        } else {
            let at = self.first_full().unwrap_or(self.work.len());
            self.work.insert(at, work);
        }
    }
    fn first_full(&self) -> Option<usize> {
        self.work
            .iter()
            .position(|w| matches!(w.kind, WorkKind::Full { .. }))
    }
    fn publish_mark(&mut self, plan: &ListPlan) {
        if !self.work.iter().any(|w| w.place == plan.place.root) {
            if let Some(mark) = self.marks.get(&plan.place.root).cloned() {
                if let Err(e) = self
                    .db
                    .expect("list database")
                    .mark_walked(&plan.place.path, &mark)
                {
                    self.failure(&plan.place, e);
                }
            }
            self.sink.list_finished(&plan.place.root);
            if self.review_after_walk.remove(&plan.place.root) {
                self.sink
                    .inventory_changed(crate::idle_prepare::inventory::Changes::Full);
            }
        }
    }
    fn request(&mut self, path: &Path) {
        let key = root_key(path);
        for plan in self.config.lists.clone() {
            if !overlaps(&plan.place.root, &key) {
                continue;
            }
            let roots = plan
                .roots
                .iter()
                .filter(|r| contains(&key, &r.range.root))
                .cloned()
                .collect::<Vec<_>>();
            let all = roots.len() == plan.roots.len();
            if !roots.is_empty() {
                self.enqueue(&plan, roots, WorkKind::Full { all });
            }
            if let Some(base) = plan
                .roots
                .iter()
                .find(|r| r.range.root != key && r.range.contains(&key))
            {
                if !crate::file_list_eligibility::is_excluded(
                    &plan.place.path,
                    path,
                    &self.config.common_excluded,
                ) {
                    let mut root = base.clone();
                    root.path = path.to_path_buf();
                    root.range.root = key.clone();
                    let range = root.range.clone();
                    self.enqueue(&plan, vec![root], WorkKind::Partial(range));
                }
            }
        }
    }
    fn full(&mut self) {
        let path = self.config.watch.path.clone();
        self.request(&path);
    }
    fn command_with_events(&mut self, command: Command, events: &Receiver<DebouncedChange>) {
        if matches!(command, Command::Start(_)) && matches!(self.phase, Phase::Held) {
            let count = events.len();
            for _ in 0..count {
                if self.cancel.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(c) = events.try_recv() {
                    self.change(c.path, c.kind, c.added_or_renamed, true);
                }
            }
        }
        if self.cancel.load(Ordering::SeqCst) {
            self.command(Command::Stop);
            return;
        }
        self.command(command);
    }
    fn command(&mut self, command: Command) {
        match command {
            Command::Start(handoffs) if matches!(self.phase, Phase::Held) => {
                self.phase = Phase::Running;
                for (place, mark) in handoffs {
                    if !self.failed.contains(&place) {
                        self.marks.insert(place, mark);
                    }
                }
                self.decide_initial();
            }
            Command::Full => {
                self.reconsider_watch();
                self.full();
            }
            Command::Walk(path) => {
                // Nobody reported changes while the watch was gone, so a new one
                // vouches for its whole place and not only for this path.
                if self.reconsider_watch() {
                    self.full();
                } else {
                    self.request(&path);
                }
            }
            Command::Recheck(path) => {
                self.casing = ExistingPathCasingCache::default();
                self.change(path, ChangeKind::Upsert, false, false);
                self.casing = ExistingPathCasingCache::default();
            }
            Command::RecheckBody(request) => self.recheck_body(request),
            Command::Stop if !matches!(self.phase, Phase::Stopped) => {
                self.phase = Phase::Stopped;
                self.cancel_work();
                self.sink.stopped();
            }
            _ => {}
        }
    }

    fn recheck_body(&mut self, request: crate::idle_prepare::inventory::BodyRecheck) {
        if !matches!(self.phase, Phase::Running) || self.cancel.load(Ordering::SeqCst) {
            return;
        }
        let path = request.path().to_path_buf();
        let key = root_key(&path);
        let Some(plan) = self
            .config
            .lists
            .iter()
            .find(|p| {
                contains(&p.place.root, &key)
                    && !p.place.excluded_roots.iter().any(|e| contains(e, &key))
            })
            .map(|p| p.place.clone())
        else {
            return;
        };
        let Some(db) = self.db else { return };
        match db.contains_file(&key) {
            Ok(true) => {
                self.casing = ExistingPathCasingCache::default();
                // Re-read on the sole place writer. An observation provided by
                // another thread could overwrite a more recent watcher update.
                self.change_observed(path, None, false, true);
                self.casing = ExistingPathCasingCache::default();
            }
            Ok(false) => {
                return;
            }
            Err(error) => {
                self.failure(&plan, error);
                return;
            }
        }
        if !self.cancel.load(Ordering::SeqCst) && !self.failed.contains(&plan.root) {
            // A failed observation can leave an unknown row even without a SQLite error.
            match db.needs_body_recheck(&key) {
                Ok(false) => {}
                Ok(true) => {
                    crate::log!(
                        "file_list: body recheck could not observe {}",
                        std::path::Path::new(&key)
                    );
                }
                Err(error) => self.failure(&plan, error),
            }
        }
        // Dropping the request releases its path, including on early returns.
    }
    /// Inspect OS watch loss only for explicit confirmation requests. Periodic
    /// health checks intentionally retain the released reconnect policy.
    /// True when a new watch was started and its place has to be walked.
    fn reconsider_watch(&mut self) -> bool {
        let lost = matches!(&self.watch, WatchState::Active(handle) | WatchState::Repairing(handle) if handle.watch_lost());
        if lost {
            self.sink.event(PlaceEvent::WatchUnavailable(
                "OS directory watch ended".into(),
            ));
            self.watch = WatchState::Offline {
                attempt: 0,
                next: None,
            };
        }
        if matches!(self.watch, WatchState::Offline { next: None, .. }) {
            match self
                .factory
                .start(&self.config.watch.path, self.events_tx.clone())
            {
                Ok(handle) => {
                    self.watch = WatchState::Repairing(handle);
                    return true;
                }
                Err(error) => {
                    self.sink.event(PlaceEvent::WatchUnavailable(error));
                    self.watch = WatchState::Offline {
                        attempt: 0,
                        next: Some(self.clock.now() + Duration::from_secs(1)),
                    };
                }
            }
        }
        false
    }
    fn cancel_work(&mut self) {
        while let Some(mut work) = self.work.pop_front() {
            if !matches!(work.kind, WorkKind::Full { .. }) {
                continue;
            }
            let (ranges, mut origins) = match &mut work.state {
                WorkState::Queued(roots) => {
                    let origins = roots
                        .iter()
                        .map(|r| crate::file_list_scan::OriginSnapshot {
                            range: r.range.clone(),
                            outcome: Some(WalkOutcome::Cancelled),
                            total_scanned: 0,
                            diag: Default::default(),
                        })
                        .collect();
                    (
                        roots.iter().map(|r| r.range.clone()).collect::<Vec<_>>(),
                        origins,
                    )
                }
                WorkState::Walking(session) => {
                    session.cancel_pending();
                    (
                        session
                            .take_finished_roots()
                            .into_iter()
                            .map(|(r, _)| r)
                            .collect(),
                        session.origin_snapshots(),
                    )
                }
            };
            for o in &mut origins {
                if o.outcome != Some(WalkOutcome::Complete) {
                    o.outcome = Some(WalkOutcome::Cancelled);
                }
            }
            for (index, range) in ranges.iter().enumerate() {
                let mut current = origins.clone();
                for later in &ranges[index + 1..] {
                    for o in &mut current {
                        if &o.range == later {
                            o.outcome = None;
                        }
                    }
                }
                self.sink.event(PlaceEvent::RangeFinished {
                    range: range.clone(),
                    origins: current,
                });
            }
        }
        self.marks.clear();
        self.partial_turn = false;
    }
    /// Decide registered origins once, after startup notifications.
    fn decide_initial(&mut self) {
        for range in std::mem::take(&mut self.unavailable) {
            self.sink.event(PlaceEvent::Initial {
                range,
                walk: false,
                available: false,
            });
        }
        for plan in self.config.lists.clone() {
            let db = self.db.expect("list database");
            match db.walked(&plan.place.path) {
                Ok(mark) => {
                    let mark = self.marks.get(&plan.place.root).cloned().or(mark);
                    let building = mark.as_deref() != Some(plan.fingerprint.as_str());
                    self.sink.list_initial(&plan.place.root, building);
                    let all = self.work.iter().any(|w| {
                        w.place == plan.place.root && matches!(w.kind, WorkKind::Full { all: true })
                    }) || !matches!(self.watch, WatchState::Active(_))
                        || matches!(self.config.startup, Startup::Check)
                        || building;
                    self.sink.event(PlaceEvent::Initial {
                        range: OwnedRange {
                            root: plan.place.root.clone(),
                            exclusions: plan.place.excluded_roots.clone(),
                        },
                        walk: all,
                        available: true,
                    });
                    if all {
                        self.enqueue(&plan, plan.roots.clone(), WorkKind::Full { all: true });
                    }
                }
                Err(e) => {
                    self.sink.list_initial(&plan.place.root, false);
                    self.sink.event(PlaceEvent::Initial {
                        range: OwnedRange {
                            root: plan.place.root.clone(),
                            exclusions: plan.place.excluded_roots.clone(),
                        },
                        walk: false,
                        available: false,
                    });
                    self.failure(&plan.place, e);
                }
            }
        }
        for plan in self.config.lists.clone() {
            self.publish_mark(&plan);
        }
    }
    /// A watched change that no list place can judge.
    fn unlisted_change(&mut self, path: PathBuf, kind: ChangeKind, added: bool) {
        // A folder timestamp changes whenever a child does; only its
        // appearance or absence concerns the registrations inside it.
        let directory = self
            .io
            .path_metadata(&path)
            .map(|m| m.is_dir() && added)
            .unwrap_or(true);
        if directory || kind == ChangeKind::Remove {
            self.sink.event(PlaceEvent::FolderChange {
                range: OwnedRange {
                    root: root_key(&path),
                    exclusions: vec![],
                },
                path,
                kind,
                from_watch: true,
            });
        } else {
            self.sink.event(change_event(path, kind, true));
        }
    }
    fn change(&mut self, path: PathBuf, kind: ChangeKind, added: bool, from_watch: bool) {
        self.change_observed(path, Some(kind), added, from_watch);
    }

    /// Recheck has no watcher event kind. Synthesize one under the same I/O
    /// permit as the observation, then use exactly the watcher delivery path.
    fn change_observed(
        &mut self,
        path: PathBuf,
        notified_kind: Option<ChangeKind>,
        added: bool,
        from_watch: bool,
    ) {
        use crate::idle_prepare::inventory::Changes;
        #[cfg(test)]
        crate::file_list_test_probe::before_change(&path);
        if self.config.lists.is_empty() {
            if from_watch {
                if path.to_string_lossy() == OVERFLOW_MARKER_PATH {
                    self.sink.event(PlaceEvent::Overflow);
                } else {
                    self.unlisted_change(
                        path,
                        notified_kind.expect("unlisted watcher event"),
                        added,
                    );
                }
            }
            return;
        }
        let sem = self.sem.clone();
        let cancel = self.cancel.clone();
        let Some(_permit) = sem.acquire_cancellable(crate::io_semaphore::IoPriority::Low, &cancel)
        else {
            return;
        };
        let kind = notified_kind.unwrap_or_else(|| {
            if matches!(self.io.try_exists(&path), Ok(false)) {
                ChangeKind::Remove
            } else {
                ChangeKind::Upsert
            }
        });
        if added || kind == ChangeKind::Remove {
            self.casing = ExistingPathCasingCache::default();
        }

        if path.to_string_lossy() == OVERFLOW_MARKER_PATH {
            self.sink.event(PlaceEvent::Overflow);
            self.review_after_walk
                .extend(self.config.lists.iter().map(|p| p.place.root.clone()));
            self.full();
            return;
        }
        let key = root_key(&path);
        if from_watch
            && !self
                .config
                .lists
                .iter()
                .any(|p| overlaps(&p.place.root, &key))
        {
            self.unlisted_change(path, kind, added);
            return;
        }
        let mut event = None;
        let mut inventory = Changes::default();
        for index in 0..self.config.lists.len() {
            let plan = self.config.lists[index].place.clone();
            let key = key.clone();
            let (place, target) = if contains(&plan.root, &key) {
                (&plan.path, path.clone())
            } else if contains(&key, &plan.root) {
                (&plan.path, plan.path.clone())
            } else {
                continue;
            };
            match apply_change_cancellable(
                self.db.expect("list database"),
                place,
                &target,
                added,
                &self.config.common_excluded,
                &protected_roots(&plan, &self.config.common_excluded),
                &self.io,
                &mut self.casing,
                &cancel,
                &mut inventory,
            ) {
                Ok(ChangeResult::Walk { path: walk, .. }) if from_watch => {
                    for work in &mut self.work {
                        if let WorkState::Walking(session) = &mut work.state {
                            session.respell(&walk, &root_key(&walk));
                        }
                    }
                    if matches!(self.phase, Phase::Held) {
                        self.command(Command::Walk(walk));
                    } else {
                        self.request(&walk);
                    }
                    event = Some(PlaceEvent::FolderChange {
                        path: path.clone(),
                        kind,
                        from_watch,
                        range: OwnedRange {
                            root: key,
                            exclusions: vec![],
                        },
                    });
                }
                Ok(ChangeResult::Removed(range)) => {
                    debug_assert!(overlaps(&range.root, &key));
                    event = Some(PlaceEvent::FolderChange {
                        path: path.clone(),
                        kind,
                        from_watch,
                        range: OwnedRange {
                            root: key,
                            exclusions: vec![],
                        },
                    });
                }
                Ok(ChangeResult::Absent(range)) if from_watch => {
                    debug_assert!(overlaps(&range.root, &key));
                    event = Some(PlaceEvent::FolderChange {
                        path: path.clone(),
                        kind,
                        from_watch,
                        range: OwnedRange {
                            root: key,
                            exclusions: vec![],
                        },
                    });
                }
                Ok(ChangeResult::Uncertain) if from_watch => {
                    event = Some(PlaceEvent::FolderChange {
                        path: path.clone(),
                        kind,
                        from_watch,
                        range: OwnedRange {
                            root: key,
                            exclusions: vec![],
                        },
                    });
                }
                Ok(ChangeResult::Changed(_)) => {
                    if event.is_none() {
                        event = Some(PlaceEvent::Change {
                            path: path.clone(),
                            kind,
                            from_watch,
                        });
                    }
                }
                Ok(_) => {}
                Err(e) => self.failure(&plan, e),
            }
        }
        if from_watch || event.is_some() {
            self.sink.event(event.unwrap_or(PlaceEvent::Change {
                path,
                kind,
                from_watch,
            }));
        }
        if !inventory.is_empty() {
            self.sink.inventory_changed(inventory);
        }
    }
    fn health(&mut self) {
        if matches!(&self.watch,WatchState::Active(h)|WatchState::Repairing(h) if h.stopped()) {
            self.sink.event(PlaceEvent::WatchUnavailable(
                "watch debounce worker ended".into(),
            ));
            self.watch = WatchState::Offline {
                attempt: 0,
                next: Some(self.clock.now() + Duration::from_secs(1)),
            };
        }
        let attempt = match &self.watch {
            WatchState::Offline {
                attempt,
                next: Some(next),
            } if *next <= self.clock.now() => Some(*attempt),
            _ => None,
        };
        if let Some(attempt) = attempt {
            match self
                .factory
                .start(&self.config.watch.path, self.events_tx.clone())
            {
                Ok(handle) => {
                    self.watch = WatchState::Repairing(handle);
                    if matches!(self.phase, Phase::Running) {
                        self.full();
                    }
                }
                Err(e) => {
                    self.sink.event(PlaceEvent::WatchUnavailable(e));
                    let attempt = attempt + 1;
                    self.watch = WatchState::Offline {
                        attempt,
                        next: RETRIES
                            .get(attempt)
                            .map(|s| self.clock.now() + Duration::from_secs(*s)),
                    };
                }
            }
        }
        self.ready_after_repair();
    }
    fn step(&mut self, sem: &GlobalIoSemaphore, cancel: &AtomicBool) {
        // Added folders go first, but a steady stream of them must not hold a
        // full walk forever, so the two kinds take turns.
        let turn = if self.partial_turn {
            self.first_full().unwrap_or(0)
        } else {
            0
        };
        let Some(mut work) = self.work.remove(turn) else {
            self.ready_after_repair();
            return;
        };
        self.partial_turn = matches!(work.kind, WorkKind::Partial(_));
        let plan = self
            .config
            .lists
            .iter()
            .find(|p| p.place.root == work.place)
            .unwrap()
            .clone();
        if let WorkState::Queued(roots) = &work.state {
            // A folder renamed or removed right after it appeared left nothing to
            // read. Its own notice removes the rows; the inventory is still whole.
            if matches!(work.kind, WorkKind::Partial(_))
                && crate::file_list_observation::observe_presence(
                    &plan.place.path,
                    &roots[0].path,
                    |p| self.io.try_exists(p),
                ) == crate::file_list_observation::Presence::Absent
            {
                self.publish_mark(&plan);
                self.ready_after_repair();
                return;
            }
            if matches!(work.kind, WorkKind::Full { .. }) {
                for r in roots {
                    self.sink.event(PlaceEvent::WalkStarted(r.range.clone()));
                }
            }
            match ScanSession::begin(
                self.db.expect("list database"),
                &plan.place.path,
                roots.clone(),
                self.config.common_excluded.clone(),
            ) {
                Ok(mut session) => {
                    session.set_protected_roots(protected_roots(
                        &plan.place,
                        &self.config.common_excluded,
                    ));
                    work.state = WorkState::Walking(session);
                }
                Err(e) => {
                    self.failure(&plan.place, e);
                    self.finish_failed_work(&work);
                    self.publish_mark(&plan);
                    return;
                }
            }
        }
        let WorkState::Walking(session) = &mut work.state else {
            unreachable!()
        };
        let mut result = session.step(&self.io, sem, cancel);
        if let Ok(Some(step)) = &mut result {
            if !step.inventory_changes.is_empty() {
                self.sink
                    .inventory_changed(std::mem::take(&mut step.inventory_changes));
            }
        }
        let done = result.is_err() || session.is_finished();
        if matches!(work.kind, WorkKind::Full { .. }) {
            if let Ok(Some(step)) = &result {
                if self.clock.now().saturating_sub(self.last_progress) >= Duration::from_millis(250)
                {
                    self.last_progress = self.clock.now();
                    self.sink.event(PlaceEvent::WalkProgress {
                        path: step.path.clone(),
                        origins: session.origin_snapshots(),
                    });
                }
            }
            let finished = session.take_finished_roots();
            for (index, (range, _)) in finished.iter().enumerate() {
                let mut origins = session.origin_snapshots();
                if cancel.load(Ordering::Relaxed) {
                    for o in &mut origins {
                        o.outcome = Some(WalkOutcome::Cancelled);
                    }
                }
                for (later, _) in &finished[index + 1..] {
                    for o in &mut origins {
                        if &o.range == later {
                            o.outcome = None;
                        }
                    }
                }
                self.sink.event(PlaceEvent::RangeFinished {
                    range: range.clone(),
                    origins,
                });
            }
        }
        if done {
            let failed = result.is_err() || session.failures > 0 || cancel.load(Ordering::Relaxed);
            if failed {
                self.marks.remove(&plan.place.root);
                // A walk already under way may have passed this folder's parent, so
                // its own success no longer proves that the inventory is whole.
                for other in self.work.iter_mut().filter(|w| w.place == work.place) {
                    if let (WorkKind::Full { all }, WorkState::Walking(_)) =
                        (&mut other.kind, &other.state)
                    {
                        *all = false;
                    }
                }
            } else if matches!(work.kind, WorkKind::Full { all: true }) {
                self.marks
                    .insert(plan.place.root.clone(), plan.fingerprint.clone());
            }
            if let WorkKind::Partial(range) = work.kind {
                self.sink.event(PlaceEvent::PartialFinished(range));
            }
            if let Err(e) = result {
                self.failure(&plan.place, e);
            }
            self.publish_mark(&plan);
            self.ready_after_repair();
        } else {
            self.work.insert(turn, work);
        }
    }
    fn finish_failed_work(&mut self, work: &Work<'_>) {
        let ranges = work.ranges();
        if let WorkKind::Partial(range) = &work.kind {
            self.sink.event(PlaceEvent::PartialFinished(range.clone()));
            return;
        }
        for (index, range) in ranges.iter().enumerate() {
            let origins = ranges
                .iter()
                .enumerate()
                .map(|(i, r)| crate::file_list_scan::OriginSnapshot {
                    range: r.clone(),
                    outcome: if i <= index {
                        Some(WalkOutcome::Incomplete)
                    } else {
                        None
                    },
                    total_scanned: 0,
                    diag: Default::default(),
                })
                .collect();
            self.sink.event(PlaceEvent::RangeFinished {
                range: range.clone(),
                origins,
            });
        }
    }
    fn ready_after_repair(&mut self) {
        if self.work.is_empty()
            && matches!(self.phase, Phase::Running)
            && matches!(self.watch, WatchState::Repairing(_))
        {
            let old = std::mem::replace(
                &mut self.watch,
                WatchState::Offline {
                    attempt: 0,
                    next: None,
                },
            );
            if let WatchState::Repairing(h) = old {
                self.watch = WatchState::Active(h);
                self.sink.event(PlaceEvent::WatchReady);
            }
        }
    }
    /// Every round grants a walk a turn after at most 64 notifications.
    fn drain_notifications(
        &mut self,
        commands: &Receiver<Command>,
        events: &Receiver<DebouncedChange>,
    ) {
        for _ in 0..64 {
            if self.cancel.load(Ordering::SeqCst) {
                self.command(Command::Stop);
                break;
            }
            match commands.try_recv() {
                Ok(c) => self.command_with_events(c, events),
                Err(crossbeam_channel::TryRecvError::Disconnected) => self.command(Command::Stop),
                Err(crossbeam_channel::TryRecvError::Empty) => {}
            }
            if matches!(self.phase, Phase::Stopped) {
                break;
            }
            if self.cancel.load(Ordering::SeqCst) {
                self.command(Command::Stop);
                break;
            }
            match events.try_recv() {
                Ok(c) => self.change(c.path, c.kind, c.added_or_renamed, true),
                Err(_) => break,
            }
        }
        if events.is_empty() {
            self.casing = ExistingPathCasingCache::default();
        }
    }
    fn timeout(&self, can_walk: bool) -> Duration {
        if can_walk && !self.work.is_empty() {
            return Duration::ZERO;
        }
        match self.watch {
            WatchState::Offline {
                next: Some(next), ..
            } => next.saturating_sub(self.clock.now()).min(HEALTH),
            _ => HEALTH,
        }
    }
}

fn protected_roots(place: &Place, common: &[PathBuf]) -> Vec<String> {
    place
        .excluded_roots
        .iter()
        .filter(|key| !common.iter().any(|p| contains(&root_key(p), key)))
        .cloned()
        .collect()
}

fn change_event(path: PathBuf, kind: ChangeKind, from_watch: bool) -> PlaceEvent {
    PlaceEvent::Change {
        path,
        kind,
        from_watch,
    }
}

struct CancelSink<S> {
    sink: S,
    stop: Arc<AtomicBool>,
}
fn guarded_sink<'a>(sink: impl PlaceSink + 'a, stop: Arc<AtomicBool>) -> Box<dyn PlaceSink + 'a> {
    Box::new(CancelSink { sink, stop })
}
impl<S: PlaceSink> PlaceSink for CancelSink<S> {
    fn event(&mut self, event: PlaceEvent) {
        if matches!(event, PlaceEvent::WatchReady) && self.stop.load(Ordering::SeqCst) {
            return;
        }
        self.sink.event(event);
    }
    fn stopped(&mut self) {
        self.sink.stopped();
    }
    fn list_initial(&mut self, key: &str, building: bool) {
        self.sink.list_initial(key, building);
    }
    fn list_finished(&mut self, key: &str) {
        self.sink.list_finished(key);
    }
    fn inventory_changed(&mut self, changes: crate::idle_prepare::inventory::Changes) {
        self.sink.inventory_changed(changes);
    }
}
pub(crate) struct PlaceControl {
    pub commands: Sender<Command>,
    cancel: Arc<AtomicBool>,
    finished: Receiver<()>,
    handle: Option<std::thread::JoinHandle<()>>,
}
impl PlaceControl {
    pub(crate) fn cancellation(&self) -> Arc<AtomicBool> {
        self.cancel.clone()
    }
    pub(crate) fn signal_stop(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        let _ = self.commands.send(Command::Stop);
    }
    pub(crate) fn join_or_shutdown(mut self, shutdown: &Receiver<()>) -> Result<(), Self> {
        let finished = crossbeam_channel::select_biased! {
            recv(shutdown) -> _ => false,
            recv(self.finished) -> _ => true,
        };
        if !finished {
            return Err(self);
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        Ok(())
    }
    pub(crate) fn join_until(mut self, deadline: Instant) -> bool {
        self.signal_stop();
        if self
            .finished
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .is_ok()
        {
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
            true
        } else {
            false
        }
    }
}
impl Drop for PlaceControl {
    fn drop(&mut self) {
        self.signal_stop();
    }
}
pub(crate) fn spawn(
    db_path: PathBuf,
    config: PlaceConfig,
    sink: impl PlaceSink + 'static,
    sem: Arc<GlobalIoSemaphore>,
    should_wait: impl Fn() -> bool + Send + 'static,
) -> std::io::Result<PlaceControl> {
    spawn_using(
        db_path,
        config,
        sink,
        sem,
        should_wait,
        NativeWatch,
        Monotonic(Instant::now()),
        FsWalkerIo,
    )
}
#[cfg(test)]
pub(crate) fn spawn_with_notifications(
    db_path: PathBuf,
    config: PlaceConfig,
    sink: impl PlaceSink + 'static,
    sem: Arc<GlobalIoSemaphore>,
    should_wait: impl Fn() -> bool + Send + 'static,
    notifications: Receiver<DebouncedChange>,
) -> std::io::Result<PlaceControl> {
    struct Forward(Receiver<DebouncedChange>);
    struct InjectedWatch;
    impl WatchHandle for InjectedWatch {
        fn stopped(&self) -> bool {
            false
        }
    }
    impl WatchFactory for Forward {
        fn start(
            &mut self,
            _path: &Path,
            events: Sender<DebouncedChange>,
        ) -> Result<Box<dyn WatchHandle>, String> {
            let notifications = self.0.clone();
            std::thread::spawn(move || {
                while let Ok(change) = notifications.recv() {
                    if events.send(change).is_err() {
                        break;
                    }
                }
            });
            Ok(Box::new(InjectedWatch))
        }
    }
    spawn_using(
        db_path,
        config,
        sink,
        sem,
        should_wait,
        Forward(notifications),
        Monotonic(Instant::now()),
        FsWalkerIo,
    )
}
fn spawn_using(
    db_path: PathBuf,
    config: PlaceConfig,
    sink: impl PlaceSink + 'static,
    sem: Arc<GlobalIoSemaphore>,
    should_wait: impl Fn() -> bool + Send + 'static,
    factory: impl WatchFactory + Send + 'static,
    clock: impl Clock + Send + 'static,
    io: impl WalkerIo + Send + 'static,
) -> std::io::Result<PlaceControl> {
    let (commands, rx) = crossbeam_channel::unbounded();
    let (tx, events) = crossbeam_channel::unbounded();
    let (done, finished) = crossbeam_channel::bounded(1);
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = cancel.clone();
    let handle = std::thread::Builder::new().name("file-list-place".into()).spawn(move || {
        let mut sink = sink;
        let mut config = config;
        let mut unavailable = vec![];
        let db = if config.lists.is_empty() { None } else {
            match FileListDb::open_at(&db_path) {
                Ok(db) => Some(db),
                Err(error) => {
                    crate::log!("file_list open: {error}");
                    crate::file_list_db::mark_for_rebuild(&db_path, &error);
                    sink.event(PlaceEvent::WriteFailed { place: config.watch.path.clone(), error: error.to_string() });
                    unavailable = unavailable_lists(&mut config);
                    None
                }
            }
        };
        let mut runtime = Runtime::new(db.as_ref(), config, sink, factory, clock, io,
            tx, (sem.clone(), stop.clone()));
        runtime.unavailable = unavailable;
        let never = crossbeam_channel::never();
        loop {
            if stop.load(Ordering::SeqCst) { break; }
            runtime.health();
            let running = matches!(runtime.phase, Phase::Running);
            if running { runtime.drain_notifications(&rx, &events); }
            if stop.load(Ordering::SeqCst) || matches!(runtime.phase, Phase::Stopped) { break; }
            if running && !runtime.work.is_empty() && !should_wait() { runtime.step(&sem, &stop); continue; }
            let wait = runtime.timeout(false);
            let active_events = if running { &events } else { &never };
            crossbeam_channel::select_biased! {
                recv(rx) -> command => match command { Ok(command) => runtime.command_with_events(command, &events), Err(_) => runtime.command(Command::Stop) },
                recv(active_events) -> change => if let Ok(change) = change {
                    runtime.change(change.path, change.kind, change.added_or_renamed, true);
                    if events.is_empty() { runtime.casing = ExistingPathCasingCache::default(); }
                },
                default(wait) => {},
            }
        }
        runtime.command(Command::Stop);
        drop(runtime);
        drop(db);
        let _ = done.send(());
    })?;
    Ok(PlaceControl {
        commands,
        cancel,
        finished,
        handle: Some(handle),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::file_list_scan::tests::CountingIo;
    use std::sync::{Mutex, atomic::AtomicU64};
    #[derive(Clone, Default)]
    struct TestClock(Arc<AtomicU64>);
    impl Clock for TestClock {
        fn now(&self) -> Duration {
            Duration::from_secs(self.0.load(Ordering::SeqCst))
        }
    }
    struct Handle(Arc<AtomicBool>);
    impl WatchHandle for Handle {
        fn stopped(&self) -> bool {
            self.0.load(Ordering::SeqCst)
        }
    }
    #[derive(Default)]
    struct Factory {
        answers: VecDeque<bool>,
        ended: Arc<AtomicBool>,
        starts: Arc<Mutex<Vec<PathBuf>>>,
        initial: Option<PathBuf>,
    }
    impl WatchFactory for Factory {
        fn start(
            &mut self,
            path: &Path,
            events: Sender<DebouncedChange>,
        ) -> Result<Box<dyn WatchHandle>, String> {
            self.starts.lock().unwrap().push(path.to_path_buf());
            if !self.answers.pop_front().unwrap_or(true) {
                return Err("test unavailable".into());
            }
            if let Some(path) = self.initial.take() {
                events
                    .send(DebouncedChange {
                        favorite_id: uuid::Uuid::nil(),
                        path,
                        kind: ChangeKind::Upsert,
                        added_or_renamed: true,
                    })
                    .unwrap();
            }
            self.ended.store(false, Ordering::SeqCst);
            Ok(Box::new(Handle(self.ended.clone())))
        }
    }
    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<PlaceEvent>>>);
    impl PlaceSink for Sink {
        fn event(&mut self, e: PlaceEvent) {
            self.0.lock().unwrap().push(e);
        }
    }
    impl PlaceSink for Sender<PlaceEvent> {
        fn event(&mut self, e: PlaceEvent) {
            let _ = self.send(e);
        }
    }
    fn config(path: &Path, list: bool) -> PlaceConfig {
        let places = crate::file_list_places::plan_places(
            &[crate::file_list_places::ListTarget {
                favorite_id: uuid::Uuid::nil(),
                path: path.to_path_buf(),
                wants_list: list,
                wants_similar_watch: true,
            }],
            &[],
            |_| false,
        );
        PlaceConfig {
            watch: places.watches[0].clone(),
            lists: places
                .list
                .into_iter()
                .map(|place| ListPlan {
                    roots: places
                        .walks
                        .iter()
                        .filter(|r| r.place == place.root)
                        .cloned()
                        .collect(),
                    place,
                    fingerprint: "f".into(),
                })
                .collect(),
            common_excluded: vec![],
            startup: Startup::Check,
        }
    }
    fn drain<F: WatchFactory, C: Clock, I: WalkerIo>(r: &mut Runtime<'_, F, C, I>) {
        let sem = GlobalIoSemaphore::new(1);
        let stop = AtomicBool::new(false);
        for _ in 0..100 {
            if r.work.is_empty() {
                return;
            }
            r.step(&sem, &stop);
        }
        panic!("walk did not finish");
    }

    /// Deliver watcher changes through the real place writer and its committed sink,
    /// starting from an already populated list without a startup traversal.
    pub(crate) fn deliver_changes_for_test(
        db: &FileListDb,
        root: &Path,
        paths: &[PathBuf],
        sink: impl PlaceSink,
    ) {
        let (tx, _) = crossbeam_channel::unbounded();
        let mut runtime = Runtime::new(
            db,
            config(root, true),
            sink,
            Factory::default(),
            TestClock::default(),
            CountingIo::default(),
            tx,
            (
                Arc::new(GlobalIoSemaphore::new(1)),
                Arc::new(AtomicBool::new(false)),
            ),
        );
        runtime.phase = Phase::Running;
        for path in paths {
            let exists = path.exists();
            let kind = if exists {
                ChangeKind::Upsert
            } else {
                ChangeKind::Remove
            };
            runtime.change(path.clone(), kind, exists, true);
        }
        drain(&mut runtime);
    }

    pub(crate) fn deliver_body_rechecks_for_test(
        db: &FileListDb,
        root: &Path,
        requests: Vec<crate::idle_prepare::inventory::BodyRecheck>,
        sink: impl PlaceSink,
    ) {
        let (tx, _) = crossbeam_channel::unbounded();
        let mut runtime = Runtime::new(
            db,
            config(root, true),
            sink,
            Factory::default(),
            TestClock::default(),
            CountingIo::default(),
            tx,
            (
                Arc::new(GlobalIoSemaphore::new(1)),
                Arc::new(AtomicBool::new(false)),
            ),
        );
        runtime.phase = Phase::Running;
        for request in requests {
            runtime.command(Command::RecheckBody(request));
        }
    }

    #[test]
    fn idle_list_state_initial_walk_restart_failure_and_matching_mark() {
        use crate::idle_prepare::inventory::{Changes, InventoryChanges, ListState};
        for (matching, stop_midway, fail) in [
            (false, false, false),
            (false, true, false),
            (false, false, true),
            (true, false, false),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("fiction");
            std::fs::create_dir(&root).unwrap();
            std::fs::write(root.join("photo.jpg"), b"fiction").unwrap();
            let child = root.join("child");
            std::fs::create_dir(&child).unwrap();
            std::fs::write(child.join("photo.jpg"), b"fiction").unwrap();
            let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
            if matching {
                db.mark_walked(&root, "f").unwrap();
            }
            if fail {
                db.write(|tx| tx.execute_batch("CREATE TRIGGER reject_file BEFORE INSERT ON list_files BEGIN SELECT RAISE(FAIL,'fiction'); END;")).unwrap();
            }
            let mut favorite = crate::settings::FavoriteEntry::new("fiction".into(), root.clone());
            favorite.auto_index_thumbs = true;
            let cfg = crate::metadata_reconfiguration::Configuration::new(&[favorite], vec![]);
            let inbox = InventoryChanges::default();
            let key = root_key(&root);
            let make = || {
                let (feed, _rx) = crossbeam_channel::unbounded();
                let sink = crate::file_list_runtime::single_test_sink_with_inventory(
                    &cfg,
                    feed,
                    inbox.clone(),
                );
                let (tx, _) = crossbeam_channel::unbounded();
                Runtime::new(
                    &db,
                    config(&root, true),
                    sink,
                    Factory::default(),
                    TestClock::default(),
                    CountingIo::default(),
                    tx,
                    (
                        Arc::new(GlobalIoSemaphore::new(1)),
                        Arc::new(AtomicBool::new(false)),
                    ),
                )
            };
            let mut runtime = make();
            assert_eq!(inbox.list_state(&key), ListState::Missing);
            runtime.command(Command::Start(vec![]));
            assert_eq!(
                inbox.list_state(&key),
                if matching {
                    ListState::Ready
                } else {
                    ListState::Building
                }
            );
            if stop_midway {
                runtime.step(&GlobalIoSemaphore::new(1), &AtomicBool::new(false));
                assert!(!runtime.work.is_empty());
                assert!(db.walked(&root).unwrap().is_none());
                runtime.command(Command::Stop);
                drop(runtime);
                assert_eq!(inbox.list_state(&key), ListState::Missing);
                runtime = make();
                runtime.command(Command::Start(vec![]));
                assert_eq!(inbox.list_state(&key), ListState::Building);
            }
            drain(&mut runtime);
            assert_eq!(inbox.list_state(&key), ListState::Ready);
            assert_eq!(inbox.take(), Changes::Full);
            assert_eq!(db.walked(&root).unwrap().is_some(), !fail);
            runtime.command(Command::Stop);
            assert_eq!(inbox.list_state(&key), ListState::Missing);
        }
    }

    #[test]
    fn idle_prepare_committed_notifications_and_body_recheck() {
        use crate::idle_prepare::inventory::{Changes, InventoryChanges, Scope};
        struct InventorySink {
            db_path: PathBuf,
            expected: Arc<Mutex<Option<(String, bool)>>>,
            inbox: InventoryChanges,
            events: Sink,
        }
        impl PlaceSink for InventorySink {
            fn event(&mut self, event: PlaceEvent) {
                self.events.event(event);
            }
            fn inventory_changed(&mut self, changes: Changes) {
                if let Some((key, present)) = &*self.expected.lock().unwrap() {
                    if matches!(&changes, Changes::Paths(paths) if paths.contains_key(key)) {
                        let reader = FileListDb::open_at(&self.db_path).unwrap();
                        assert_eq!(reader.contains_file(key).unwrap(), *present);
                        if *present {
                            assert!(!reader.needs_body_recheck(key).unwrap());
                        }
                    }
                }
                self.inbox.publish(changes);
            }
        }
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("fiction");
        std::fs::create_dir(&root).unwrap();
        let image = root.join("a.jpg");
        let key = root_key(&image);
        std::fs::write(&image, b"fictional image").unwrap();
        let path = t.path().join("list.db");
        let db = FileListDb::open_at(&path).unwrap();
        let inbox = InventoryChanges::default();
        let events = Sink::default();
        let expected = Arc::new(Mutex::new(Some((key.clone(), true))));
        let (tx, _) = crossbeam_channel::unbounded();
        let mut r = Runtime::new(
            &db,
            config(&root, true),
            InventorySink {
                db_path: path,
                expected: expected.clone(),
                inbox: inbox.clone(),
                events: events.clone(),
            },
            Factory::default(),
            TestClock::default(),
            CountingIo::default(),
            tx,
            (
                Arc::new(GlobalIoSemaphore::new(1)),
                Arc::new(AtomicBool::new(false)),
            ),
        );
        r.command(Command::Start(vec![]));
        drain(&mut r);
        assert!(
            matches!(inbox.take(), Changes::Paths(paths) if paths.get(&key) == Some(&Scope::File))
        );
        // Identical watcher result still reaches the original sink, but not idle.
        let original_events = events.0.lock().unwrap().len();
        r.change(image.clone(), ChangeKind::Upsert, false, true);
        assert_eq!(events.0.lock().unwrap().len(), original_events + 1);
        assert!(inbox.take().is_empty());
        r.command(Command::Full);
        drain(&mut r);
        assert!(inbox.take().is_empty());

        let unknown = |db: &FileListDb| {
            let mut f = db.directory_images(&root).unwrap().remove(0);
            f.body_mtime_ms = None;
            f.body_size = None;
            db.upsert_file(&f).unwrap();
        };
        unknown(&db);
        let reads_before = r.io.reads.borrow().len();
        r.command(Command::RecheckBody(
            inbox.begin_recheck(image.clone()).unwrap(),
        ));
        let changes = inbox.take();
        assert!(matches!(changes, Changes::Paths(paths) if paths.get(&key) == Some(&Scope::File)));
        assert!(inbox.begin_recheck(image.clone()).is_some());
        let known = db.directory_images(&root).unwrap().remove(0);
        assert!(known.body_mtime_ms.is_some());
        assert!(known.body_size.is_some());
        assert_eq!(r.io.reads.borrow().len(), reads_before);

        // §5.2 requires refreshing the inventory if preparation observes a
        // different signature. B2a limited this to unknown bodies; known
        // rows must also be re-observed by the place writer.
        std::fs::write(&image, b"new fictional image with different size").unwrap();
        r.command(Command::RecheckBody(
            inbox.begin_recheck(image.clone()).unwrap(),
        ));
        let changes = inbox.take();
        assert!(matches!(changes, Changes::Paths(paths) if paths.get(&key) == Some(&Scope::File)));
        assert!(inbox.begin_recheck(image.clone()).is_some());
        assert_ne!(db.directory_images(&root).unwrap(), vec![known]);
        let updated = db.directory_images(&root).unwrap();
        let expected_events = events.0.lock().unwrap().len();
        r.command(Command::RecheckBody(
            inbox.begin_recheck(image.clone()).unwrap(),
        ));
        let changes = inbox.take();
        assert!(changes.is_empty());
        assert!(inbox.begin_recheck(image.clone()).is_some());
        assert_eq!(db.directory_images(&root).unwrap(), updated);
        let recheck_events = events.0.lock().unwrap()[expected_events..].to_vec();
        let expected_events = events.0.lock().unwrap().len();
        r.change(image.clone(), ChangeKind::Upsert, false, true);
        assert_eq!(events.0.lock().unwrap()[expected_events..], recheck_events);
        assert_eq!(recheck_events.len(), 1);
        assert!(inbox.take().is_empty());

        // A full walk discovers the changed signature even without a watcher.
        std::fs::write(&image, b"another fictional image modification").unwrap();
        r.command(Command::Full);
        drain(&mut r);
        assert!(
            matches!(inbox.take(), Changes::Paths(paths) if paths.get(&key) == Some(&Scope::File))
        );

        // Sidecar notices keep their original index routing, but the inventory
        // consumer gets the changed image's committed key, including removal.
        let side = root.join("a.jpg.txt");
        std::fs::write(&side, b"fictional sidecar").unwrap();
        r.change(side.clone(), ChangeKind::Upsert, true, true);
        assert!(
            matches!(inbox.take(), Changes::Paths(paths) if paths.get(&key) == Some(&Scope::File))
        );
        std::fs::remove_file(&side).unwrap();
        r.change(side, ChangeKind::Remove, false, true);
        assert!(
            matches!(inbox.take(), Changes::Paths(paths) if paths.get(&key) == Some(&Scope::File))
        );

        // A normal watcher update interleaved before the pending recheck wins.
        unknown(&db);
        let request = inbox.begin_recheck(image.clone()).unwrap();
        std::fs::write(&image, b"even newer fictional image").unwrap();
        r.change(image.clone(), ChangeKind::Upsert, false, true);
        let newer = db.directory_images(&root).unwrap();
        assert!(newer[0].body_size.is_some());
        r.command(Command::RecheckBody(request));
        assert_eq!(db.directory_images(&root).unwrap(), newer);
        assert!(
            matches!(inbox.take(), Changes::Paths(paths) if paths.get(&key) == Some(&Scope::File))
        );
        assert!(inbox.begin_recheck(image.clone()).is_some());

        // A known row whose image disappeared is removed and completes too.
        *expected.lock().unwrap() = Some((key.clone(), false));
        let previous_events = events.0.lock().unwrap().len();
        std::fs::remove_file(&image).unwrap();
        r.command(Command::RecheckBody(
            inbox.begin_recheck(image.clone()).unwrap(),
        ));
        let changes = inbox.take();
        assert!(matches!(changes, Changes::Paths(paths) if paths.contains_key(&key)));
        assert!(inbox.begin_recheck(image.clone()).is_some());
        assert!(!db.contains_file(&key).unwrap());
        assert!(
            matches!(&events.0.lock().unwrap()[previous_events..], [PlaceEvent::FolderChange { path, kind: ChangeKind::Remove, from_watch: true, .. }] if path == &image)
        );
        let previous_events = events.0.lock().unwrap().len();
        // An unlisted file must not be introduced by a body recheck.
        std::fs::write(&image, b"fictional unlisted image").unwrap();
        r.command(Command::RecheckBody(
            inbox.begin_recheck(image.clone()).unwrap(),
        ));
        let changes = inbox.take();
        assert!(changes.is_empty());
        assert!(inbox.begin_recheck(image.clone()).is_some());
        assert!(!db.contains_file(&key).unwrap());
        assert_eq!(events.0.lock().unwrap().len(), previous_events);
        std::fs::remove_file(&image).unwrap();

        r.change(
            PathBuf::from(OVERFLOW_MARKER_PATH),
            ChangeKind::Upsert,
            false,
            true,
        );
        drain(&mut r);
        assert_eq!(inbox.take(), Changes::Full);
    }

    #[test]
    #[cfg(windows)]
    fn idle_prepare_recheck_updates_observed_filename_casing() {
        use crate::idle_prepare::inventory::InventoryChanges;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("fiction");
        std::fs::create_dir(&root).unwrap();
        let before = root.join("MixedPhoto.jpg");
        let after = root.join("MIXEDPHOTO.jpg");
        std::fs::write(&before, b"fictional image").unwrap();
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let (tx, _) = crossbeam_channel::unbounded();
        let mut runtime = Runtime::new(
            &db,
            config(&root, true),
            Sink::default(),
            Factory::default(),
            TestClock::default(),
            CountingIo::default(),
            tx,
            (
                Arc::new(GlobalIoSemaphore::new(1)),
                Arc::new(AtomicBool::new(false)),
            ),
        );
        runtime.command(Command::Start(vec![]));
        drain(&mut runtime);
        assert!(
            db.directory_images(&root).unwrap()[0]
                .real_path
                .as_ref()
                .unwrap()
                .ends_with("/MixedPhoto.jpg")
        );
        std::fs::rename(&before, &after).unwrap();
        let inbox = InventoryChanges::default();
        runtime.command(Command::RecheckBody(
            inbox.begin_recheck(after.clone()).unwrap(),
        ));
        assert!(inbox.begin_recheck(after).is_some());
        let row = db.directory_images(&root).unwrap().remove(0);
        assert_eq!(row.path, root_key(&before));
        assert!(row.real_path.unwrap().ends_with("/MIXEDPHOTO.jpg"));
    }

    #[test]
    fn first_ready_precedes_walk_and_recovery_ready_follows_walk_even_after_start_failure() {
        for initial_ok in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("root");
            std::fs::create_dir(&root).unwrap();
            let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
            let sink = Sink::default();
            let clock = TestClock::default();
            let factory = Factory {
                answers: VecDeque::from([initial_ok, true]),
                ..Default::default()
            };
            let ended = factory.ended.clone();
            let (tx, _) = crossbeam_channel::unbounded();
            let mut r = Runtime::new(
                &db,
                config(&root, true),
                sink.clone(),
                factory,
                clock.clone(),
                CountingIo::default(),
                tx,
                (
                    Arc::new(GlobalIoSemaphore::new(1)),
                    Arc::new(AtomicBool::new(false)),
                ),
            );
            assert!(r.io.reads.borrow().is_empty());
            assert!(r.work.is_empty());
            // A request before Start waits as unstarted work and is not repeated.
            r.command(Command::Full);
            assert_eq!(r.work.len(), 1);
            assert!(r.io.reads.borrow().is_empty());
            r.command(Command::Start(vec![]));
            assert_eq!(r.work.len(), 1);
            drain(&mut r);
            {
                let events = sink.0.lock().unwrap();
                assert!(matches!(events[0], PlaceEvent::WatchReady) == initial_ok);
                assert!(events.iter().any(|e| matches!(
                    e,
                    PlaceEvent::RangeFinished {origins,..} if origins.iter().any(|o|o.outcome==Some(WalkOutcome::Complete))
                )));
            }
            ended.store(true, Ordering::SeqCst);
            r.health();
            clock.0.store(1, Ordering::SeqCst);
            r.health();
            assert!(matches!(r.watch, WatchState::Repairing(_)));
            drain(&mut r);
            let events = sink.0.lock().unwrap();
            assert!(matches!(events.last(), Some(PlaceEvent::WatchReady)));
            let ready = events
                .iter()
                .rposition(|e| matches!(e, PlaceEvent::WatchReady))
                .unwrap();
            assert!(matches!(
                events[ready - 1],
                PlaceEvent::RangeFinished { .. }
            ));
        }
    }

    #[test]
    fn retries_follow_one_two_four_eight_sixteen_and_watch_only_does_not_walk() {
        let temp = tempfile::tempdir().unwrap();
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let clock = TestClock::default();
        let factory = Factory {
            answers: VecDeque::from(vec![false; 6]),
            ..Default::default()
        };
        let starts = factory.starts.clone();
        let (tx, _) = crossbeam_channel::unbounded();
        let mut r = Runtime::new(
            &db,
            config(temp.path(), false),
            Sink::default(),
            factory,
            clock.clone(),
            CountingIo::default(),
            tx,
            (
                Arc::new(GlobalIoSemaphore::new(1)),
                Arc::new(AtomicBool::new(false)),
            ),
        );
        r.command(Command::Start(vec![]));
        for (now, count) in [
            (0, 1),
            (1, 2),
            (2, 2),
            (3, 3),
            (6, 3),
            (7, 4),
            (14, 4),
            (15, 5),
            (30, 5),
            (31, 6),
            (60, 6),
        ] {
            clock.0.store(now, Ordering::SeqCst);
            r.health();
            assert_eq!(starts.lock().unwrap().len(), count);
        }
        assert!(r.work.is_empty());
        assert!(r.io.reads.borrow().is_empty());
        r.command(Command::Full);
        clock.0.store(61, Ordering::SeqCst);
        r.health();
        assert_eq!(starts.lock().unwrap().len(), 7);
        assert!(matches!(r.watch, WatchState::Active(_)));
    }

    #[test]
    fn paused_walk_still_applies_changes_rechecks_only_emit_changes_and_overflow_walks_all() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let image = root.join("a.jpg");
        std::fs::write(&image, b"image").unwrap();
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let sink = Sink::default();
        let (tx, _) = crossbeam_channel::unbounded();
        let mut r = Runtime::new(
            &db,
            config(&root, true),
            sink.clone(),
            Factory::default(),
            TestClock::default(),
            CountingIo::default(),
            tx,
            (
                Arc::new(GlobalIoSemaphore::new(1)),
                Arc::new(AtomicBool::new(false)),
            ),
        );
        r.command(Command::Start(vec![]));
        r.change(image.clone(), ChangeKind::Upsert, true, true);
        assert!(r.io.reads.borrow().is_empty());
        let count = sink.0.lock().unwrap().len();
        r.command(Command::Recheck(image.clone()));
        assert_eq!(sink.0.lock().unwrap().len(), count);
        r.change(image.clone(), ChangeKind::Upsert, false, true);
        assert_eq!(sink.0.lock().unwrap().len(), count + 1);
        std::fs::remove_file(&image).unwrap();
        r.change(image.clone(), ChangeKind::Remove, false, true);
        assert!(db.directory_images(&root).unwrap().is_empty());
        drain(&mut r);
        r.change(
            PathBuf::from(OVERFLOW_MARKER_PATH),
            ChangeKind::Upsert,
            false,
            true,
        );
        assert!(db.walked(&root).unwrap().is_none());
        drain(&mut r);
        assert_eq!(r.io.reads.borrow().len(), 2);
        assert!(
            sink.0
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, PlaceEvent::Overflow))
        );
    }

    #[test]
    fn write_failure_notifies_once_invalidates_mark_and_worker_continues() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let image = root.join("a.jpg");
        std::fs::write(&image, b"image").unwrap();
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        db.write(|tx|tx.execute_batch("CREATE TRIGGER reject_file BEFORE INSERT ON list_files BEGIN SELECT RAISE(FAIL,'test'); END;")).unwrap();
        let sink = Sink::default();
        let (tx, _) = crossbeam_channel::unbounded();
        let mut r = Runtime::new(
            &db,
            config(&root, true),
            sink.clone(),
            Factory::default(),
            TestClock::default(),
            CountingIo::default(),
            tx,
            (
                Arc::new(GlobalIoSemaphore::new(1)),
                Arc::new(AtomicBool::new(false)),
            ),
        );
        r.command(Command::Start(vec![]));
        drain(&mut r);
        r.change(image.clone(), ChangeKind::Upsert, false, true);
        assert_eq!(
            sink.0
                .lock()
                .unwrap()
                .iter()
                .filter(|e| matches!(e, PlaceEvent::WriteFailed { .. }))
                .count(),
            1
        );
        assert!(db.walked(&root).unwrap().is_none());
        assert!(sink.0.lock().unwrap().iter().any(|e| matches!(
            e,
            PlaceEvent::RangeFinished {origins,..} if origins.iter().any(|o|o.outcome==Some(WalkOutcome::Incomplete))
        )));
        db.write(|tx| tx.execute_batch("DROP TRIGGER reject_file;"))
            .unwrap();
        r.change(image, ChangeKind::Upsert, false, true);
        assert_eq!(db.directory_images(&root).unwrap().len(), 1);
    }

    #[test]
    fn stop_mid_walk_cancels_without_reading_the_remaining_folders() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir_all(root.join("child")).unwrap();
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let sink = Sink::default();
        let (tx, _) = crossbeam_channel::unbounded();
        let mut r = Runtime::new(
            &db,
            config(&root, true),
            sink.clone(),
            Factory::default(),
            TestClock::default(),
            CountingIo::default(),
            tx,
            (
                Arc::new(GlobalIoSemaphore::new(1)),
                Arc::new(AtomicBool::new(false)),
            ),
        );
        r.command(Command::Start(vec![]));
        r.step(&GlobalIoSemaphore::new(1), &AtomicBool::new(false));
        r.command(Command::Stop);
        assert_eq!(r.io.reads.borrow().len(), 1);
        assert!(db.walked(&root).unwrap().is_none());
        assert!(sink.0.lock().unwrap().iter().any(|e| matches!(
            e,
            PlaceEvent::RangeFinished {origins,..} if origins.iter().any(|o|o.outcome==Some(WalkOutcome::Cancelled))
        )));
    }

    #[test]
    fn channel_worker_holds_watch_events_until_start_and_can_stop_while_held_or_paused() {
        for start in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("root");
            std::fs::create_dir(&root).unwrap();
            let image = root.join("a.jpg");
            std::fs::write(&image, b"image").unwrap();
            let db_path = temp.path().join("list.db");
            let (sink, events) = crossbeam_channel::unbounded();
            let factory = Factory {
                initial: Some(image),
                ..Default::default()
            };
            let control = spawn_using(
                db_path.clone(),
                config(&root, true),
                sink,
                Arc::new(GlobalIoSemaphore::new(1)),
                || true,
                factory,
                TestClock::default(),
                CountingIo::default(),
            )
            .unwrap();
            assert_eq!(
                events.recv_timeout(Duration::from_secs(5)).unwrap(),
                PlaceEvent::WatchReady
            );
            let observer = FileListDb::open_at(&db_path).unwrap();
            assert!(observer.directory_images(&root).unwrap().is_empty());
            if start {
                control.commands.send(Command::Start(vec![])).unwrap();
                loop {
                    if matches!(
                        events.recv_timeout(Duration::from_secs(5)).unwrap(),
                        PlaceEvent::Change { .. }
                    ) {
                        break;
                    }
                }
                assert_eq!(observer.directory_images(&root).unwrap().len(), 1);
            }
            assert!(control.join_until(Instant::now() + Duration::from_secs(5)));
            if !start {
                assert!(observer.directory_images(&root).unwrap().is_empty());
            }
        }
    }

    #[test]
    fn similar_only_outer_watch_owns_two_independent_list_places() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("outer");
        let a = root.join("a");
        let b = root.join("b");
        std::fs::create_dir_all(a.join("child")).unwrap();
        std::fs::create_dir_all(b.join("child")).unwrap();
        let targets = [(root.clone(), false), (a.clone(), true), (b.clone(), true)]
            .into_iter()
            .enumerate()
            .map(
                |(i, (path, wants_list))| crate::file_list_places::ListTarget {
                    favorite_id: uuid::Uuid::from_u128(i as u128),
                    path,
                    wants_list,
                    wants_similar_watch: true,
                },
            )
            .collect::<Vec<_>>();
        let places = crate::file_list_places::plan_places(&targets, &[], |_| false);
        let config = PlaceConfig {
            watch: places.watches[0].clone(),
            lists: places
                .list
                .into_iter()
                .map(|place| ListPlan {
                    roots: places
                        .walks
                        .iter()
                        .filter(|r| r.place == place.root)
                        .cloned()
                        .collect(),
                    place,
                    fingerprint: "f".into(),
                })
                .collect(),
            common_excluded: vec![],
            startup: Startup::Check,
        };
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let (tx, _) = crossbeam_channel::unbounded();
        let mut runtime = Runtime::new(
            &db,
            config,
            Sink::default(),
            Factory::default(),
            TestClock::default(),
            CountingIo::default(),
            tx,
            (
                Arc::new(GlobalIoSemaphore::new(1)),
                Arc::new(AtomicBool::new(false)),
            ),
        );
        runtime.command(Command::Start(vec![]));
        assert_eq!(runtime.work.len(), 2);
        drain(&mut runtime);
        let reads = runtime
            .io
            .reads
            .borrow()
            .iter()
            .map(|p| root_key(p))
            .collect::<Vec<_>>();
        assert_eq!(
            reads,
            vec![
                root_key(&a),
                root_key(&a.join("child")),
                root_key(&b),
                root_key(&b.join("child"))
            ]
        );
    }

    #[test]
    fn start_then_full_before_any_read_emits_each_list_range_once_even_with_outer_watch() {
        // An inner request ahead of them is merged into the whole-place walk.
        for (outer_watch, inner_first) in [(false, false), (true, false), (false, true)] {
            let temp = tempfile::tempdir().unwrap();
            let outer = temp.path().join("outer");
            let root = outer.join("list");
            let inner = root.join("inner");
            std::fs::create_dir_all(&inner).unwrap();
            let mut targets = vec![
                crate::file_list_places::ListTarget {
                    favorite_id: uuid::Uuid::from_u128(1),
                    path: root.clone(),
                    wants_list: true,
                    wants_similar_watch: true,
                },
                crate::file_list_places::ListTarget {
                    favorite_id: uuid::Uuid::from_u128(2),
                    path: inner.clone(),
                    wants_list: true,
                    wants_similar_watch: false,
                },
            ];
            if outer_watch {
                targets.push(crate::file_list_places::ListTarget {
                    favorite_id: uuid::Uuid::nil(),
                    path: outer,
                    wants_list: false,
                    wants_similar_watch: true,
                });
            }
            let places = crate::file_list_places::plan_places(&targets, &[], |_| false);
            let config = PlaceConfig {
                watch: places.watches[0].clone(),
                lists: vec![ListPlan {
                    place: places.list[0].clone(),
                    roots: places.walks,
                    fingerprint: "f".into(),
                }],
                common_excluded: vec![],
                startup: Startup::Check,
            };
            let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
            let sink = Sink::default();
            let (tx, _) = crossbeam_channel::unbounded();
            let mut runtime = Runtime::new(
                &db,
                config,
                sink.clone(),
                Factory::default(),
                TestClock::default(),
                CountingIo::default(),
                tx,
                (
                    Arc::new(GlobalIoSemaphore::new(1)),
                    Arc::new(AtomicBool::new(false)),
                ),
            );
            let image = inner.join("a.jpg");
            std::fs::write(&image, b"image").unwrap();
            if inner_first {
                runtime.command(Command::Walk(inner.clone()));
            }
            runtime.command(Command::Start(vec![]));
            runtime.command(Command::Full);
            assert_eq!(runtime.work.len(), 1);
            assert!(runtime.io.reads.borrow().is_empty());
            drain(&mut runtime);
            assert_eq!(db.directory_images(&inner).unwrap().len(), 1);
            assert_eq!(db.walked(&root).unwrap().as_deref(), Some("f"));
            let events = sink.0.lock().unwrap();
            assert_eq!(
                events
                    .iter()
                    .filter(|e| matches!(e, PlaceEvent::WalkStarted(_)))
                    .count(),
                4 + usize::from(inner_first)
            );
            let finished = events
                .iter()
                .filter_map(|e| match e {
                    PlaceEvent::RangeFinished { range, origins, .. } => Some((range, origins)),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(finished.len(), 2);
            assert_eq!(finished[0].0.root, root_key(&inner));
            assert_eq!(finished[1].0.root, root_key(&root));
            assert!(
                crate::index_list_compare::intersection(finished[0].0, finished[1].0).is_none()
            );
            let first = finished[0].1;
            assert_eq!(first.len(), 2);
            assert_eq!(
                first
                    .iter()
                    .find(|o| o.range.root == root_key(&inner))
                    .unwrap()
                    .outcome,
                Some(WalkOutcome::Complete)
            );
            assert!(
                first
                    .iter()
                    .find(|o| o.range.root == root_key(&root))
                    .unwrap()
                    .outcome
                    .is_none()
            );
            assert_eq!(finished[1].1.len(), 2);
            assert!(
                finished[1]
                    .1
                    .iter()
                    .all(|o| o.outcome == Some(WalkOutcome::Complete))
            );
            assert_eq!(
                runtime
                    .io
                    .reads
                    .borrow()
                    .iter()
                    .map(|p| root_key(p))
                    .collect::<Vec<_>>(),
                vec![root_key(&inner), root_key(&root)]
            );
        }
    }
    #[test]
    fn watch_only_change_classifies_paths_without_enumeration_or_a_busy_global_permit() {
        struct NoIo;
        impl WalkerIo for NoIo {
            type Entries = std::vec::IntoIter<std::io::Result<std::fs::DirEntry>>;
            fn read_dir(&self, _: &Path) -> std::io::Result<Self::Entries> {
                panic!("watch-only must not enumerate")
            }
            fn file_type(&self, _: &std::fs::DirEntry) -> std::io::Result<std::fs::FileType> {
                panic!("watch-only must not inspect file type")
            }
            fn metadata(&self, _: &std::fs::DirEntry) -> std::io::Result<std::fs::Metadata> {
                panic!("watch-only must not stat entries")
            }
            fn path_metadata(&self, _: &Path) -> std::io::Result<std::fs::Metadata> {
                Err(std::io::ErrorKind::NotFound.into())
            }
            fn try_exists(&self, _: &Path) -> std::io::Result<bool> {
                panic!("watch-only must not probe existence")
            }
        }
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("list.db");
        let config = config(temp.path(), false);
        let sem = Arc::new(GlobalIoSemaphore::new(1));
        let worker_sem = sem.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let permit = sem
            .acquire_cancellable(crate::io_semaphore::IoPriority::Low, &cancel)
            .unwrap();
        let (sink, events) = crossbeam_channel::unbounded();
        let worker = std::thread::spawn(move || {
            let db = FileListDb::open_at(&path).unwrap();
            let (tx, _) = crossbeam_channel::unbounded();
            let mut runtime = Runtime::new(
                &db,
                config,
                sink,
                Factory::default(),
                TestClock::default(),
                NoIo,
                tx,
                (worker_sem, worker_cancel),
            );
            runtime.command(Command::Start(vec![]));
            runtime.change(
                PathBuf::from("x:/watch/new"),
                ChangeKind::Upsert,
                true,
                true,
            );
            runtime.change(
                PathBuf::from("x:/watch/old"),
                ChangeKind::Remove,
                false,
                true,
            );
        });
        assert_eq!(
            events.recv_timeout(Duration::from_secs(5)).unwrap(),
            PlaceEvent::WatchReady
        );
        let upsert = events.recv_timeout(Duration::from_secs(5));
        let remove = events.recv_timeout(Duration::from_secs(5));
        cancel.store(true, Ordering::SeqCst);
        drop(permit);
        worker.join().unwrap();
        assert!(matches!(
            upsert,
            Ok(PlaceEvent::FolderChange {
                kind: ChangeKind::Upsert,
                ..
            })
        ));
        assert!(matches!(
            remove,
            Ok(PlaceEvent::FolderChange {
                kind: ChangeKind::Remove,
                ..
            })
        ));
    }
    #[test]
    fn start_announces_exactly_one_initial_decision_before_walk_or_skip() {
        for skip in [false, true] {
            let t = tempfile::tempdir().unwrap();
            let root = t.path().join("root");
            std::fs::create_dir(&root).unwrap();
            let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
            db.mark_walked(&root, "f").unwrap();
            let sink = Sink::default();
            let (tx, _) = crossbeam_channel::unbounded();
            let mut cfg = config(&root, true);
            cfg.startup = if skip {
                Startup::SkipMatching
            } else {
                Startup::Check
            };
            let mut runtime = Runtime::new(
                &db,
                cfg,
                sink.clone(),
                Factory::default(),
                TestClock::default(),
                CountingIo::default(),
                tx,
                (
                    Arc::new(GlobalIoSemaphore::new(1)),
                    Arc::new(AtomicBool::new(false)),
                ),
            );
            runtime.command(Command::Start(vec![]));
            runtime.command(Command::Start(vec![]));
            let events = sink.0.lock().unwrap();
            assert_eq!(
                events
                    .iter()
                    .filter(|e| matches!(e, PlaceEvent::Initial { .. }))
                    .count(),
                1
            );
            assert!(
                matches!(&events[1],PlaceEvent::Initial {walk,available:true,..} if *walk==!skip)
            );
            assert_eq!(runtime.work.is_empty(), skip);
        }
    }
    pub(crate) fn stop_held_sink_for_test(sink: impl PlaceSink) {
        let (tx, _) = crossbeam_channel::unbounded();
        let mut runtime = Runtime::new(
            None::<&FileListDb>,
            config(Path::new("D:/Photos"), false),
            sink,
            Factory::default(),
            TestClock::default(),
            CountingIo::default(),
            tx,
            (
                Arc::new(GlobalIoSemaphore::new(1)),
                Arc::new(AtomicBool::new(false)),
            ),
        );
        assert!(matches!(runtime.phase, Phase::Held));
        assert!(runtime.work.is_empty());
        runtime.command(Command::Stop);
    }
    include!("file_list_supervisor_review_tests.rs");
    include!("file_list_supervisor_reconfigure_tests.rs");
}
