//! One worker owns supervisor handles. UI submits snapshots and reads short-lived views.
use crate::indexer_supervisor::{self, SupervisorControl, SupervisorHandle, SupervisorParams};
use crate::metadata_ownership::{MetadataOwnership, metadata_ownership, root_key};
use crate::settings::FavoriteEntry;
use miv_startup::{Lane, Outcome, Stage, span};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Clone)]
pub(crate) struct Configuration {
    pub favorites: Vec<FavoriteEntry>,
    pub excluded: Vec<PathBuf>,
    pub ownership: MetadataOwnership,
    pub similar_passwords: Option<crate::pdf_passwords::PdfPasswordStore>,
    pub skip_offline_change_scan: bool,
}
impl Configuration {
    pub fn new(favorites: &[FavoriteEntry], excluded: Vec<PathBuf>) -> Self {
        Self {
            favorites: favorites.to_vec(),
            ownership: metadata_ownership(favorites, &excluded),
            excluded,
            similar_passwords: None,
            skip_offline_change_scan: false,
        }
    }
    fn exclusions(&self) -> HashSet<String> {
        self.excluded.iter().map(|p| root_key(p)).collect()
    }
}

#[derive(Default)]
enum PendingChecks {
    #[default]
    Idle,
    All,
    Favorites(HashSet<Uuid>),
}

pub(crate) struct View {
    pub controls: HashMap<Uuid, SupervisorControl>,
    pub favorites: Vec<FavoriteEntry>,
    pub pending: Option<Configuration>,
    pub busy: bool,
    pub shutdown: Option<Instant>,
    pub reconciliation_ms: u64,
    pub failed_cleaned: usize,
    checks: PendingChecks,
    place_router: crate::file_list_runtime::Router,
    #[cfg(test)]
    pub(crate) full_check_dispatched: usize,
}
pub(crate) struct Shared {
    pub state: Mutex<View>,
    pub changed: Condvar,
    shutdown_tx: crossbeam_channel::Sender<()>,
    shutdown_rx: crossbeam_channel::Receiver<()>,
    #[cfg(test)]
    gate: Mutex<Option<Arc<dyn Fn(&Configuration, &'static str) + Send + Sync>>>,
}
impl Shared {
    fn checkpoint(&self, config: &Configuration, phase: &'static str) {
        #[cfg(test)]
        if let Some(gate) = self.gate.lock().unwrap().clone() {
            gate(config, phase);
        }
        #[cfg(not(test))]
        let _ = (config, phase);
    }
}

pub(crate) struct Runtime {
    pub shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

#[derive(Clone)]
pub(crate) struct Stores {
    pub derived_text_epoch: Arc<std::sync::atomic::AtomicU64>,
    pub derived_text_paths: crate::derived_text::DerivedTextPaths,
    pub meta: Arc<crate::fts_meta::FtsMetaDb>,
    pub fts: Arc<crate::fts_index::FtsIndex>,
    pub writer: Arc<crate::fts_writer_dispatcher::FtsWriterDispatcher>,
    pub reporter: Arc<crate::fts_integrity::FailureReporter>,
    pub io: Arc<crate::io_semaphore::GlobalIoSemaphore>,
    pub gate: Arc<crate::activity_gate::ActivityGate>,
    pub similar: Option<crate::similar_index::SimilarIndexNotifier>,
}

impl Runtime {
    pub(crate) fn place_router(&self) -> crate::file_list_runtime::Router {
        self.shared.state.lock().unwrap().place_router.clone()
    }
    pub fn start(stores: Stores, initial: Configuration) -> std::io::Result<Self> {
        Self::start_inner(
            stores,
            initial,
            #[cfg(test)]
            None,
        )
    }
    fn start_inner(
        stores: Stores,
        initial: Configuration,
        #[cfg(test)] gate: Option<Arc<dyn Fn(&Configuration, &'static str) + Send + Sync>>,
    ) -> std::io::Result<Self> {
        let first_config = initial.clone();
        let (shutdown_tx, shutdown_rx) = crossbeam_channel::bounded(1);
        let shared = Arc::new(Shared {
            state: Mutex::new(View {
                controls: HashMap::new(),
                favorites: Vec::new(),
                pending: None,
                busy: true,
                shutdown: None,
                reconciliation_ms: 0,
                failed_cleaned: 0,
                checks: PendingChecks::Idle,
                place_router: crate::file_list_runtime::Router::default(),
                #[cfg(test)]
                full_check_dispatched: 0,
            }),
            changed: Condvar::new(),
            shutdown_tx,
            shutdown_rx,
            #[cfg(test)]
            gate: Mutex::new(gate),
        });
        let shared_worker = Arc::clone(&shared);
        let worker = std::thread::Builder::new()
            .name("metadata-reconfigure".into())
            .spawn(move || {
                #[cfg(test)]
                shared_worker.checkpoint(&first_config, "before_snapshot");
                run(stores, shared_worker, first_config)
            })?;
        Ok(Self {
            shared,
            worker: Some(worker),
        })
    }
    pub fn submit(&self, config: Configuration) {
        let mut view = self.shared.state.lock().unwrap();
        if view.shutdown.is_none() {
            view.pending = Some(config);
            self.shared.changed.notify_one();
        }
    }
    /// The worker consumes this after supervisor adoption, including requests during init.
    pub fn request_full_check(&self) {
        let mut view = self.shared.state.lock().unwrap();
        if view.shutdown.is_none() {
            view.checks = PendingChecks::All;
            self.shared.changed.notify_one();
        }
    }
    pub fn request_favorite_check(&self, id: Uuid) {
        let mut view = self.shared.state.lock().unwrap();
        if view.shutdown.is_none() {
            match &mut view.checks {
                PendingChecks::All => {}
                PendingChecks::Favorites(ids) => {
                    ids.insert(id);
                }
                PendingChecks::Idle => view.checks = PendingChecks::Favorites(HashSet::from([id])),
            }
            self.shared.changed.notify_one();
        }
    }
    #[cfg(test)]
    pub(crate) fn full_check_requested_for_test(&self) -> bool {
        let view = self.shared.state.lock().unwrap();
        matches!(view.checks, PendingChecks::All) || view.full_check_dispatched != 0
    }
    #[cfg(test)]
    pub(crate) fn wait_full_check_dispatched_for_test(&self) {
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut view = self.shared.state.lock().unwrap();
        while view.full_check_dispatched == 0 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "full check was not dispatched");
            view = self.shared.changed.wait_timeout(view, remaining).unwrap().0;
        }
    }
    fn signal_shutdown(&self) -> Instant {
        let mut view = self.shared.state.lock().unwrap();
        let deadline = *view
            .shutdown
            .get_or_insert_with(|| Instant::now() + Duration::from_secs(4));
        let _ = self.shared.shutdown_tx.try_send(());
        for control in view.controls.values() {
            control.signal_stop();
        }
        view.place_router
            .request(crate::file_list_supervisor::Command::Stop);
        self.shared.changed.notify_all();
        deadline
    }
    pub fn shutdown(&mut self) {
        let _ = self.shutdown_worker();
    }
    fn shutdown_worker(&mut self) -> bool {
        let deadline = self.signal_shutdown();
        if let Some(worker) = self.worker.take() {
            while !worker.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            if worker.is_finished() {
                return worker.join().is_ok();
            }
            // Dropping an unfinished JoinHandle detaches it, including handles owned there.
            return false;
        }
        true
    }
}

pub(crate) fn cleanup_failure(stores: &Stores, error: &(impl std::fmt::Display + std::fmt::Debug)) {
    stores.reporter.report("metadata cleanup", error);
}

/// Background FIFO puts cleanup behind batches whose cancelled caller abandoned the reply.
fn delete_paths(
    stores: &Stores,
    paths: Vec<String>,
    affected_roots: &[String],
) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    stores
        .writer
        .batch(
            Vec::new(),
            paths.clone(),
            true,
            true,
            crate::fts_writer_dispatcher::WriterPriority::Background,
        )
        .map_err(|e| e.to_string())?;
    stores
        .meta
        .delete_paths_and_invalidate_scans(&paths, affected_roots)
        .map_err(|error| {
            cleanup_failure(stores, &error);
            error.to_string()
        })?;
    Ok(())
}

struct StartupCleanupTargets {
    paths: Vec<String>,
    roots: HashSet<String>,
    owner_rows: usize,
}

#[derive(Debug, PartialEq, Eq)]
struct IntegrityCounts {
    owner_rows: u64,
    not_ok_rows: u64,
    ok_rows: u64,
    segments: usize,
    live_docs: u64,
}

impl IntegrityCounts {
    fn new(
        owner_rows: usize,
        not_ok_rows: u64,
        searcher: &tantivy::Searcher,
    ) -> Result<Self, String> {
        let owner_rows = owner_rows as u64;
        let ok_rows = owner_rows.checked_sub(not_ok_rows).ok_or_else(|| {
            "startup integrity: Failed rows exceed pre-cleanup ownership rows".to_owned()
        })?;
        Ok(Self {
            owner_rows,
            not_ok_rows,
            ok_rows,
            segments: searcher.segment_readers().len(),
            live_docs: searcher.num_docs(),
        })
    }
    fn missing_suspected(&self) -> bool {
        self.live_docs < self.ok_rows
    }
}

/// Reuse the existing worker, ownership count and loaded reader without a UI barrier.
/// A shortage reserves the next startup; it never wipes a reader already published by manager.
fn startup_integrity_check(stores: &Stores, owner_rows: usize) -> Result<IntegrityCounts, String> {
    let started = Instant::now();
    let not_ok_rows = stores
        .meta
        .count_not_ok()
        .map_err(|error| error.to_string())?;
    let searcher = stores.fts.searcher();
    let counts = IntegrityCounts::new(owner_rows, not_ok_rows, &searcher)?;
    let integrity_check_ms = started.elapsed().as_secs_f64() * 1000.0;
    if crate::perf::is_enabled() {
        crate::perf::event(
            "startup",
            "fts_integrity_check",
            None,
            0,
            &[
                ("feature_enabled", true.into()),
                ("owner_rows", counts.owner_rows.into()),
                ("not_ok_rows", counts.not_ok_rows.into()),
                ("ok_rows", counts.ok_rows.into()),
                ("segments", counts.segments.into()),
                ("live_docs", counts.live_docs.into()),
                ("integrity_check_ms", integrity_check_ms.into()),
                ("missing_suspected", counts.missing_suspected().into()),
            ],
        );
    }
    crate::logger::log(format!(
        "fts startup integrity: owner_rows={}, not_ok_rows={}, ok_rows={}, segments={}, live_docs={}, integrity_check_ms={integrity_check_ms:.3}, missing_suspected={} (count only, not path integrity)",
        counts.owner_rows,
        counts.not_ok_rows,
        counts.ok_rows,
        counts.segments,
        counts.live_docs,
        counts.missing_suspected()
    ));
    if counts.missing_suspected() {
        stores.reporter.report(
            "startup integrity",
            &format!(
                "live_docs={} < ok_rows={}; rebuild reserved for next startup",
                counts.live_docs, counts.ok_rows
            ),
        );
    }
    Ok(counts)
}

/// Retain only invalid rows; the visitor must not re-enter the locked metadata DB.
fn collect_startup_cleanup_targets(
    meta: &crate::fts_meta::FtsMetaDb,
    config: &Configuration,
) -> Result<StartupCleanupTargets, String> {
    let mut roots = HashSet::new();
    let mut paths = Vec::new();
    let owner_rows = meta
        .for_each_path_owner(|path, id| {
            let valid = Uuid::parse_str(id)
                .ok()
                .and_then(|id| config.ownership.favorites.get(&id))
                .and_then(|f| f.owned_range.as_ref())
                .is_some_and(|r| r.contains(path));
            if !valid {
                if let Some(owner) = config.ownership.owner(path) {
                    roots.insert(owner.root.clone());
                }
                paths.push(path.to_owned());
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(StartupCleanupTargets {
        paths,
        roots,
        owner_rows,
    })
}

/// Reconciliation must run before any supervisor; orphan IDs are included.
pub(crate) fn startup_cleanup(
    stores: &Stores,
    config: &Configuration,
) -> Result<HashSet<String>, String> {
    let started = Instant::now();
    let query_started = Instant::now();
    let StartupCleanupTargets {
        paths,
        roots,
        owner_rows,
    } = collect_startup_cleanup_targets(&stores.meta, config).map_err(|error| {
        cleanup_failure(stores, &error);
        error
    })?;
    // Includes the ownership check. Rows and the DB lock are released before deleting.
    let query_ms = query_started.elapsed().as_secs_f64() * 1000.0;
    // Compare this same pre-cleanup reader snapshot before any delete or reconciliation.
    if let Err(error) = startup_integrity_check(stores, owner_rows) {
        cleanup_failure(stores, &error);
        return Err(error);
    }
    let count = paths.len();
    let result = delete_paths(stores, paths, &roots.iter().cloned().collect::<Vec<_>>());
    if crate::perf::is_enabled() {
        crate::perf::event(
            "startup",
            "metadata_out_of_range_cleanup",
            None,
            0,
            &[
                ("rows", count.into()),
                ("owner_rows", owner_rows.into()),
                ("integrity_feature_enabled", true.into()),
                ("query_ms", query_ms.into()),
                // The streaming collector only grows, so its final size is its peak.
                ("peak_collected_rows", count.into()),
                (
                    "ms",
                    started.elapsed().as_secs_f64().mul_add(1000.0, 0.0).into(),
                ),
                ("success", result.is_ok().into()),
            ],
        );
    }
    result?;
    Ok(roots)
}

fn cleanup_derived_text_removed(
    paths: &crate::derived_text::DerivedTextPaths,
    config: &Configuration,
) {
    for (kind, path) in paths.iter() {
        if !path.exists() {
            continue;
        }
        let result = crate::derived_text::PendingStore::open(kind, path).and_then(|db| {
            let ranges: Vec<_> = config
                .favorites
                .iter()
                .flat_map(|favorite| {
                    crate::metadata_ownership::OwnedRange {
                        root: root_key(&favorite.path),
                        exclusions: Vec::new(),
                    }
                    .sql_ranges()
                })
                .collect();
            db.cleanup_removed(&ranges)
        });
        if let Err(error) = result {
            crate::logger::log(format!(
                "derived text {kind:?} removed cleanup failed: {error}"
            ));
        }
    }
}

fn dispatch_full_check(
    stores: &Stores,
    view: &mut View,
    places: Option<&crate::file_list_runtime::Owner>,
) {
    match std::mem::take(&mut view.checks) {
        PendingChecks::All => {
            if let Some(similar) = &stores.similar {
                similar.request_full_all();
            }
            view.place_router
                .request(crate::file_list_supervisor::Command::Full);
            #[cfg(test)]
            {
                view.full_check_dispatched += 1;
            }
        }
        PendingChecks::Favorites(ids) => {
            for favorite in view.favorites.iter().filter(|f| ids.contains(&f.id)) {
                if let Some(owner) = places {
                    owner.request_favorite(favorite.id);
                }
                view.place_router
                    .request(crate::file_list_supervisor::Command::Walk(
                        favorite.path.clone(),
                    ));
            }
        }
        PendingChecks::Idle => {}
    }
}

fn configure_similar(stores: &Stores, config: &Configuration) {
    if let Some(similar) = &stores.similar {
        if let Some(passwords) = config
            .similar_passwords
            .clone()
            .or_else(|| similar.password_snapshot())
        {
            similar.configure(
                &config.favorites,
                passwords,
                Some(stores.gate.clone()),
                config.excluded.clone(),
            );
        }
    }
}

fn cleanup_indexes(
    stores: &Stores,
    shared: &Shared,
    old: &Configuration,
    next: &Configuration,
    group: &crate::file_list_runtime::ChangeGroup,
) {
    let previous_exclusions = old.exclusions();
    let newly_excluded = next
        .exclusions()
        .into_iter()
        .filter(|root| {
            !previous_exclusions
                .iter()
                .any(|old| crate::metadata_ownership::contains(old, root))
        })
        .flat_map(|root| {
            crate::metadata_ownership::OwnedRange {
                root,
                exclusions: Vec::new(),
            }
            .sql_ranges()
        })
        .collect::<Vec<_>>();
    if !newly_excluded.is_empty() {
        let affected_roots = old
            .ownership
            .favorites
            .values()
            .chain(next.ownership.favorites.values())
            .map(|favorite| favorite.root.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let result = stores
            .writer
            .purge_path_ranges(
                newly_excluded.clone(),
                crate::fts_writer_dispatcher::WriterPriority::Background,
            )
            .map_err(|e| e.to_string())
            .and_then(|()| {
                stores
                    .meta
                    .delete_path_ranges_and_invalidate_scans(&newly_excluded, &affected_roots)
                    .map(|_| ())
                    .map_err(|error| {
                        cleanup_failure(&stores, &error);
                        error.to_string()
                    })
            });
        if let Err(e) = result {
            crate::logger::log(format!("metadata range cleanup failed: {e}"));
        }
    }
    for id in group {
        let previous = old.ownership.favorites.get(id);
        let current = next.ownership.favorites.get(id);
        // A list-only favorite adds no item-index cleanup/ingest work. Keep
        // the existing cleanup behavior for metadata and similar registrations.
        if !previous.is_some_and(|p| p.effective_metadata)
            && !current.is_some_and(|p| p.effective_metadata)
            && !old
                .favorites
                .iter()
                .chain(&next.favorites)
                .any(|f| f.id == *id && f.auto_index_similar)
        {
            continue;
        }
        let purge = previous.is_some_and(|p| {
            current
                .is_none_or(|n| p.root != n.root || (p.effective_metadata && !n.effective_metadata))
        });
        let affected_roots = previous
            .into_iter()
            .chain(current)
            .map(|favorite| favorite.root.clone())
            .collect::<Vec<_>>();
        let result = if purge {
            stores
                .writer
                .purge_favorite(
                    *id,
                    crate::fts_writer_dispatcher::WriterPriority::Background,
                )
                .map_err(|e| e.to_string())
                .and_then(|()| {
                    stores
                        .meta
                        .delete_all_for_favorite_and_invalidate_scans(*id, &affected_roots)
                        .map(|_| ())
                        .map_err(|error| {
                            cleanup_failure(&stores, &error);
                            error.to_string()
                        })
                })
        } else {
            stores
                .meta
                .list_paths_outside_range(*id, current.and_then(|c| c.owned_range.as_ref()))
                .map_err(|error| {
                    cleanup_failure(&stores, &error);
                    error.to_string()
                })
                .and_then(|paths| delete_paths(&stores, paths, &affected_roots))
        };
        if let Err(e) = result {
            crate::logger::log(format!("metadata favorite cleanup failed: {e}"));
        }
        if shared.state.lock().unwrap().shutdown.is_some() {
            break;
        }
    }
}

fn start_group(
    stores: &Stores,
    shared: &Shared,
    handles: &mut HashMap<Uuid, SupervisorHandle>,
    places: &mut Option<crate::file_list_runtime::Owner>,
    next: &Configuration,
    next_places: crate::file_list_places::Places,
    group: &crate::file_list_runtime::ChangeGroup,
    migration: Option<(Option<&rusqlite::Connection>, bool)>,
) {
    let router = shared.state.lock().unwrap().place_router.clone();
    for favorite in &next.favorites {
        if !group.contains(&favorite.id) || handles.contains_key(&favorite.id) {
            continue;
        }
        let owned = &next.ownership.favorites[&favorite.id];
        if !owned.effective_metadata {
            continue;
        }
        // Shutdown and spawn adoption are serialized by this short state lock.
        let mut view = shared.state.lock().unwrap();
        if view.shutdown.is_some() {
            return;
        }
        let h = indexer_supervisor::spawn_connected(
            SupervisorParams {
                derived_text_epoch: Arc::clone(&stores.derived_text_epoch),
                derived_text_paths: stores.derived_text_paths.clone(),
                favorite_id: favorite.id,
                favorite_root: favorite.path.clone(),
                excluded_roots: owned.excluded_roots.clone(),
                enable_metadata_index: owned.effective_metadata,
                skip_initial_scan: false,
                similar_notifier: None,
            },
            Arc::clone(&stores.meta),
            Arc::clone(&stores.fts),
            Arc::clone(&stores.writer),
            Arc::clone(&stores.io),
            Arc::clone(&stores.gate),
            stores
                .derived_text_paths
                .path(crate::derived_text::DerivedTextKind::Caption)
                .parent()
                .expect("data directory")
                .join("file_list.db"),
            router.callback(),
        );
        view.controls.insert(favorite.id, h.control());
        handles.insert(favorite.id, h);
    }
    if shared.state.lock().unwrap().shutdown.is_some() {
        return;
    }
    {
        let feeds = handles
            .iter()
            .map(|(id, h)| (*id, h.control().feed_sender()))
            .collect();
        let prepared = crate::file_list_runtime::Owner::prepare_planned(
            next,
            feeds,
            stores,
            router,
            Some(group),
            migration,
            next_places,
            || shared.state.lock().unwrap().shutdown.is_some(),
        );
        match prepared {
            Ok(mut ready) => {
                let view = shared.state.lock().unwrap();
                if let Some(deadline) = view.shutdown {
                    drop(view);
                    ready.signal_stop();
                    ready.join_until(deadline);
                    return;
                }
                ready.start();
                drop(view);
                if let Some(current) = places.as_mut() {
                    current.absorb(ready);
                } else {
                    *places = Some(ready);
                }
            }
            Err(error) => {
                crate::logger::log(format!("file list preparation: {error}"));
                for id in group {
                    if let (Some(h), Some(range)) = (
                        handles.get(id),
                        next.ownership
                            .favorites
                            .get(id)
                            .and_then(|o| o.owned_range.clone()),
                    ) {
                        h.control().feed(crate::index_list_feed::Event::Initial {
                            range,
                            walk: false,
                            available: false,
                        });
                    }
                }
            }
        }
    }
}

fn start_initial(
    stores: &Stores,
    shared: &Shared,
    initial: &Configuration,
    planned: &crate::file_list_places::Places,
    handles: &mut HashMap<Uuid, SupervisorHandle>,
    places: &mut Option<crate::file_list_runtime::Owner>,
) {
    shared.checkpoint(initial, "snapshot");
    if shared.state.lock().unwrap().shutdown.is_some() {
        return;
    }
    let migrate = !planned.list.is_empty() && crate::file_list_runtime::migration_needed(stores);
    let source = if migrate {
        match stores
            .meta
            .database_path()
            .and_then(|p| crate::file_list_migration::open_startup_snapshot(&p))
        {
            Ok(source) => Some(source),
            Err(e) => {
                crate::logger::log(format!("file list startup snapshot: {e}"));
                None
            }
        }
    } else {
        None
    };
    let t = Instant::now();
    let cleanup = span(Lane::Metadata, Stage::MetadataCleanup);
    let result = startup_cleanup(stores, initial);
    cleanup.finish(if result.is_ok() {
        Outcome::Ok
    } else {
        Outcome::Error
    });
    if let Err(e) = result {
        crate::logger::log(format!("metadata startup cleanup failed: {e}"));
    }
    let reconciliation = span(Lane::Metadata, Stage::MetadataReconciliation);
    let result = crate::indexer_manager::run_reconciliation_via_dispatcher(
        &stores.meta,
        &stores.fts,
        &stores.writer,
        &initial.favorites,
    );
    reconciliation.finish(if result.is_ok() {
        Outcome::Ok
    } else {
        Outcome::Error
    });
    match result {
        Ok(report) => shared.state.lock().unwrap().failed_cleaned = report.failed_cleaned,
        Err(e) => crate::logger::log(format!("metadata reconciliation failed: {e}")),
    }
    shared.state.lock().unwrap().reconciliation_ms = t.elapsed().as_millis() as u64;
    crate::perf::emit_ms("startup", "fts_reconciliation", 0, t);
    configure_similar(stores, initial);
    let group = initial.ownership.favorites.keys().copied().collect();
    start_group(
        stores,
        shared,
        handles,
        places,
        initial,
        planned.clone(),
        &group,
        Some((source.as_ref(), migrate && source.is_none())),
    );
    cleanup_derived_text_removed(&stores.derived_text_paths, initial);
    if crate::perf::is_enabled() {
        crate::perf::event(
            "startup",
            "metadata_supervisors_started",
            None,
            0,
            &[
                ("supervisors", handles.len().into()),
                ("integrity_feature_enabled", true.into()),
            ],
        );
    }
    span(Lane::Metadata, Stage::MetadataOrchestrationIdle).finish(Outcome::Ok);
}

fn publish_applied(shared: &Shared, config: &Configuration) {
    let mut view = shared.state.lock().unwrap();
    view.favorites = config.favorites.clone();
    view.busy = false;
    shared.changed.notify_all();
    drop(view);
    shared.checkpoint(config, "applied");
}

fn run(stores: Stores, shared: Arc<Shared>, initial: Configuration) {
    let mut handles = HashMap::new();
    let mut places = None;
    let mut applied = crate::file_list_runtime::plan(&initial);
    let mut old = initial;
    start_initial(&stores, &shared, &old, &applied, &mut handles, &mut places);
    // Migration can publish rows without an enumeration (matching startup
    // marks). Notify the consumer even when it saw an empty/unpublished DB.
    let router = shared.state.lock().unwrap().place_router.clone();
    router.inventory_changes().full_review();
    publish_applied(&shared, &old);
    let mut interrupted = None;
    'configuration: loop {
        let mut next = {
            let mut view = shared.state.lock().unwrap();
            while view.pending.is_none()
                && matches!(view.checks, PendingChecks::Idle)
                && view.shutdown.is_none()
            {
                view = shared.changed.wait(view).unwrap();
            }
            if view.shutdown.is_some() {
                break;
            }
            if view.pending.is_none() {
                dispatch_full_check(&stores, &mut view, places.as_ref());
                shared.changed.notify_all();
                continue;
            }
            view.busy = true;
            view.pending.take().unwrap()
        };
        if !crate::file_list_runtime::relevant_changed(&old, &next) {
            configure_similar(&stores, &next);
            old = next;
            // The App publishes per-kind target/range changes to idle preparation.
            // With the same list topology there is no inventory change to report.
            publish_applied(&shared, &old);
            continue;
        }
        let mut group = crate::file_list_runtime::ChangeGroup::default();
        loop {
            group = crate::file_list_runtime::change_group(&old, &next, &group);
            interrupted = Some((next.clone(), group.clone()));
            for id in &group {
                if let Some(h) = handles.get(id) {
                    h.signal_stop();
                }
            }
            if let Some(owner) = &places {
                owner.signal_group(&group);
            }
            shared.checkpoint(&next, "joining");
            if let Some(owner) = &mut places {
                if !owner.join_group(&group, &shared.shutdown_rx) {
                    shared.checkpoint(&next, "group_join_cancelled");
                    break 'configuration;
                }
            }
            for id in &group {
                if let Some(h) = handles.remove(id) {
                    if let Err(h) = h.join_or_shutdown(&shared.shutdown_rx) {
                        handles.insert(*id, h);
                        break 'configuration;
                    }
                }
                shared.state.lock().unwrap().controls.remove(id);
            }
            shared.checkpoint(&next, "joined");
            let mut view = shared.state.lock().unwrap();
            if view.shutdown.is_some() {
                break 'configuration;
            }
            if let Some(latest) = view.pending.take() {
                drop(view);
                next = latest;
                continue;
            }
            break;
        }
        let planned = crate::file_list_runtime::plan_change(&old, &next, &applied, &group);
        if let Err(e) = crate::file_list_runtime::cleanup(&applied, &planned, &group, &stores) {
            crate::logger::log(format!("file list cleanup: {e}"));
        }
        applied = planned.clone();
        let previous = std::mem::replace(&mut old, next);
        interrupted = None;
        shared.checkpoint(&old, "cleaned");
        if shared.state.lock().unwrap().shutdown.is_some() {
            break;
        }
        configure_similar(&stores, &old);
        cleanup_indexes(&stores, &shared, &previous, &old, &group);
        start_group(
            &stores,
            &shared,
            &mut handles,
            &mut places,
            &old,
            planned,
            &group,
            None,
        );
        // Covers removal of the last list as well. Surviving rebuilt places
        // publish again after their initial walk has committed.
        let router = shared.state.lock().unwrap().place_router.clone();
        router.inventory_changes().full_review();
        publish_applied(&shared, &old);
    }
    finish_runtime(
        &stores,
        &shared,
        handles,
        places,
        &old,
        &applied,
        interrupted,
    );
}

fn finish_runtime(
    stores: &Stores,
    shared: &Shared,
    handles: HashMap<Uuid, SupervisorHandle>,
    places: Option<crate::file_list_runtime::Owner>,
    old: &Configuration,
    applied: &crate::file_list_places::Places,
    interrupted: Option<(Configuration, crate::file_list_runtime::ChangeGroup)>,
) {
    let deadline = shared
        .state
        .lock()
        .unwrap()
        .shutdown
        .unwrap_or_else(Instant::now);
    if let Some(owner) = &places {
        owner.signal_stop();
    }
    for h in handles.values() {
        h.signal_stop();
    }
    for (_, h) in handles {
        h.join_until(deadline);
    }
    let joined = places.is_none_or(|owner| owner.join_until(deadline));
    let (config, seeds) = interrupted.map_or((None, Default::default()), |(c, g)| (Some(c), g));
    let latest = shared.state.lock().unwrap().pending.take().or(config);
    if !joined {
        crate::logger::log("file list shutdown timed out; unapplied marks left for next startup");
    } else if let Some(config) = latest {
        if seeds.is_empty() && !crate::file_list_runtime::relevant_changed(old, &config) {
            return;
        }
        let group = crate::file_list_runtime::change_group(old, &config, &seeds);
        let planned = crate::file_list_runtime::plan_change(old, &config, applied, &group);
        if let Err(e) =
            crate::file_list_runtime::clear_group_marks(applied, &planned, &group, stores)
        {
            crate::logger::log(format!("file list unapplied configuration: {e}"));
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::mpsc;
    fn favorite(id: u128, path: PathBuf, on: bool) -> FavoriteEntry {
        FavoriteEntry {
            cover_auto_crop: Default::default(),
            id: Uuid::from_u128(id),
            name: id.to_string(),
            path,
            auto_index_metadata: on,
            auto_index_similar: false,
            auto_index_structure: false,
            auto_index_thumbs: false,
            idle_prepare_auto_tags: false,
            idle_prepare_captions: false,
            idle_prepare_range: crate::settings::IdlePrepareRange::All,
        }
    }
    pub(crate) fn stores(tmp: &std::path::Path) -> Stores {
        stores_with_writer(tmp, |fts| fts.writer().unwrap())
    }
    fn stores_with_writer(
        tmp: &std::path::Path,
        make_writer: impl FnOnce(&crate::fts_index::FtsIndex) -> tantivy::IndexWriter,
    ) -> Stores {
        let meta = Arc::new(crate::fts_meta::FtsMetaDb::open_at(&tmp.join("meta.db")).unwrap());
        let fts = Arc::new(crate::fts_index::FtsIndex::open_at(&tmp.join("fts")).unwrap());
        let reporter = crate::fts_integrity::FailureReporter::new(Arc::clone(&meta));
        let writer = crate::fts_writer_dispatcher::FtsWriterDispatcher::start_with_reporter(
            make_writer(&fts),
            Arc::clone(&fts),
            Arc::clone(&reporter),
        );
        Stores {
            derived_text_epoch: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            derived_text_paths: crate::derived_text::DerivedTextPaths::with_caption_path(
                tmp.join("ai_caption.db"),
            ),
            meta,
            fts,
            writer,
            reporter,
            io: Arc::new(crate::io_semaphore::GlobalIoSemaphore::new(1)),
            gate: Arc::new(crate::activity_gate::ActivityGate::new(0)),
            similar: None,
        }
    }
    fn settled(runtime: &Runtime) {
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut v = runtime.shared.state.lock().unwrap();
        while v.busy || v.pending.is_some() {
            let (next, _) = runtime
                .shared
                .changed
                .wait_timeout(v, Duration::from_secs(1))
                .unwrap();
            v = next;
            assert!(Instant::now() < deadline, "reconfiguration stuck");
        }
    }
    fn list_mark(data: &std::path::Path, root: &std::path::Path) -> Option<String> {
        crate::file_list_db::FileListDb::open_at(&data.join("file_list.db"))
            .unwrap()
            .walked(root)
            .unwrap()
    }
    fn initial_done(runtime: &Runtime) {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let ready = runtime
                .shared
                .state
                .lock()
                .unwrap()
                .controls
                .values()
                .all(|c| c.snapshot_stats().initial_scan_done);
            if ready {
                return;
            }
            assert!(Instant::now() < deadline, "initial scan stuck");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn has_doc(stores: &Stores, path: &str) -> bool {
        crate::fts_index::find_doc_by_path(&stores.fts.searcher(), stores.fts.fields(), path)
            .unwrap()
            .is_some()
    }

    /// Ownership/cleanup fixtures must have one live document per SQLite Ok row.
    /// Deliberate missing-document fixtures do not call this helper.
    fn seed_documents(stores: &Stores, paths: impl IntoIterator<Item = (String, Uuid)>) {
        let docs = paths
            .into_iter()
            .map(|(path, favorite_id)| crate::fts_index::IndexDoc {
                display_path: path.clone(),
                path,
                container: crate::fts_index::Container::Fs,
                zip_entry: String::new(),
                favorite_id,
                kind: crate::fts_index::IndexKind::Image,
                mtime: 1,
                file_size: 1,
                norms: Default::default(),
            })
            .collect();
        stores
            .writer
            .batch(
                docs,
                Vec::new(),
                true,
                true,
                crate::fts_writer_dispatcher::WriterPriority::Background,
            )
            .unwrap();
    }

    #[test]
    fn startup_integrity_counts_empty_equal_failed_orphan_and_deleted_alive_docs() {
        let tmp = tempfile::tempdir().unwrap();
        let stores = stores_with_writer(tmp.path(), |fts| {
            // One indexing thread puts all three documents in one segment. Keeping
            // merging disabled then retains the deleted slot for the alive-count check.
            let writer = fts
                .index()
                .writer_with_num_threads(1, 64 * 1024 * 1024)
                .unwrap();
            writer.set_merge_policy(Box::new(tantivy::merge_policy::NoMergePolicy));
            writer
        });
        assert_eq!(startup_integrity_check(&stores, 0).unwrap().live_docs, 0);
        let id = Uuid::new_v4();
        let mut docs = Vec::new();
        for path in ["c:/ok.jpg", "c:/failed.jpg", "c:/deleted.jpg"] {
            stores
                .meta
                .upsert_meta_ok(
                    path,
                    id,
                    std::path::Path::new("c:/"),
                    crate::fts_index::IndexKind::Image,
                    1,
                    1,
                )
                .unwrap();
            docs.push(crate::fts_index::IndexDoc {
                display_path: path.into(),
                path: path.into(),
                container: crate::fts_index::Container::Fs,
                zip_entry: String::new(),
                favorite_id: id,
                kind: crate::fts_index::IndexKind::Image,
                mtime: 1,
                file_size: 1,
                norms: Default::default(),
            });
        }
        stores
            .writer
            .batch(
                docs,
                Vec::new(),
                true,
                true,
                crate::fts_writer_dispatcher::WriterPriority::Background,
            )
            .unwrap();
        let equal = startup_integrity_check(&stores, 3).unwrap();
        assert_eq!((equal.ok_rows, equal.live_docs), (3, 3));
        assert!(!equal.missing_suspected());
        stores.meta.mark_failed("c:/failed.jpg").unwrap();
        stores
            .writer
            .batch(
                Vec::new(),
                vec!["c:/deleted.jpg".into()],
                true,
                true,
                crate::fts_writer_dispatcher::WriterPriority::Background,
            )
            .unwrap();
        stores
            .meta
            .delete_paths_and_invalidate_scans(&["c:/deleted.jpg".into()], &[])
            .unwrap();
        let snapshot = stores.fts.searcher();
        assert_eq!(snapshot.num_docs(), 2);
        assert!(
            snapshot
                .segment_readers()
                .iter()
                .map(|segment| segment.max_doc() as u64)
                .sum::<u64>()
                > snapshot.num_docs(),
            "fixture must retain a deleted slot; max_doc is not the alive count"
        );
        let owner_rows = stores.meta.for_each_path_owner(|_, _| {}).unwrap();
        let counts = startup_integrity_check(&stores, owner_rows).unwrap();
        assert_eq!(
            (
                counts.owner_rows,
                counts.not_ok_rows,
                counts.ok_rows,
                counts.live_docs
            ),
            (2, 1, 1, 2)
        );
        assert!(!counts.missing_suspected());
        // No settings favorite is passed: even orphan Ok rows count across the whole store.
        stores
            .meta
            .upsert_meta_ok(
                "c:/orphan.jpg",
                Uuid::new_v4(),
                std::path::Path::new("c:/"),
                crate::fts_index::IndexKind::Image,
                1,
                1,
            )
            .unwrap();
        let counts = startup_integrity_check(&stores, 3).unwrap();
        assert_eq!((counts.ok_rows, counts.live_docs), (2, 2));
        assert!(
            !counts.missing_suspected(),
            "extra Failed document can mask a missing orphan; count is not integrity proof"
        );
        stores
            .meta
            .upsert_meta_ok(
                "c:/another-missing.jpg",
                id,
                std::path::Path::new("c:/"),
                crate::fts_index::IndexKind::Image,
                1,
                1,
            )
            .unwrap();
        assert!(
            startup_integrity_check(&stores, 4)
                .unwrap()
                .missing_suspected()
        );
        assert!(stores.meta.tantivy_rebuild_pending().unwrap());
        assert_eq!(
            stores.fts.searcher().num_docs(),
            2,
            "current published reader is never wiped"
        );
        assert!(stores.meta.get("c:/another-missing.jpg").unwrap().is_some());
        assert_eq!(stores.reporter.take_notifications().len(), 1);
    }

    #[test]
    fn startup_integrity_large_shortage_and_excess_do_not_claim_path_integrity() {
        let mut counts = IntegrityCounts {
            owner_rows: 840_464,
            not_ok_rows: 0,
            ok_rows: 840_464,
            segments: 2,
            live_docs: 399,
        };
        assert!(counts.missing_suspected());
        counts.live_docs = counts.ok_rows;
        assert!(!counts.missing_suspected());
        counts.live_docs += 1;
        assert!(!counts.missing_suspected());
    }

    #[test]
    fn startup_integrity_duplicate_documents_can_mask_a_missing_path() {
        let tmp = tempfile::tempdir().unwrap();
        let meta = crate::fts_meta::FtsMetaDb::open_at(&tmp.path().join("meta.db")).unwrap();
        let fts = crate::fts_index::FtsIndex::open_at(&tmp.path().join("fts")).unwrap();
        let id = Uuid::new_v4();
        for path in ["c:/a.jpg", "c:/missing.jpg"] {
            meta.upsert_meta_ok(
                path,
                id,
                std::path::Path::new("c:/"),
                crate::fts_index::IndexKind::Image,
                1,
                1,
            )
            .unwrap();
        }
        let mut writer = fts.writer().unwrap();
        for _ in 0..2 {
            // Deliberately bypass the application's delete+add upsert invariant to
            // demonstrate why an equal count cannot certify persisted path integrity.
            writer
                .add_document(tantivy::doc!(fts.fields().path => "c:/a.jpg"))
                .unwrap();
        }
        writer.commit().unwrap();
        fts.reload_reader().unwrap();
        let snapshot = fts.searcher();
        let counts = IntegrityCounts::new(
            meta.for_each_path_owner(|_, _| {}).unwrap(),
            meta.count_not_ok().unwrap(),
            &snapshot,
        )
        .unwrap();
        assert_eq!((counts.ok_rows, counts.live_docs), (2, 2));
        assert!(!counts.missing_suspected());
        assert!(
            crate::fts_index::find_doc_by_path(&snapshot, fts.fields(), "c:/missing.jpg")
                .unwrap()
                .is_none()
        );
    }

    /// SQL/Rust microbenchmark only. This cannot satisfy the cold/warm, UI-ready,
    /// skip-setting and I/O-contention adoption gate; the experiment stays OFF.
    #[test]
    #[ignore = "generates an isolated 840,464-row SQLite+Tantivy fixture; run explicitly"]
    fn startup_integrity_large_copy_fixture_cost() {
        let tmp = tempfile::tempdir().unwrap();
        let meta_path = tmp.path().join("fts_meta.db");
        let meta = crate::fts_meta::FtsMetaDb::open_at(&meta_path).unwrap();
        let fts = crate::fts_index::FtsIndex::open_at(&tmp.path().join("fts")).unwrap();
        let id = Uuid::new_v4();
        let mut writer = fts.writer().unwrap();
        let mut conn = rusqlite::Connection::open(&meta_path).unwrap();
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL")
            .unwrap();
        let tx = conn.transaction().unwrap();
        {
            let mut insert = tx.prepare("INSERT INTO files(path,favorite_id,favorite_root,kind,mtime,file_size,indexed_at,index_version,index_generation,status) VALUES(?1,?2,'c:/fixture','image',1,1,1,?3,0,0)").unwrap();
            for row in 0..840_464 {
                let path = format!("c:/fixture/{row:07}.jpg");
                insert
                    .execute(rusqlite::params![
                        path,
                        id.to_string(),
                        crate::fts_meta::INDEX_VERSION
                    ])
                    .unwrap();
                crate::fts_index::upsert_doc(
                    &writer,
                    fts.fields(),
                    &crate::fts_index::IndexDoc {
                        display_path: path.clone(),
                        path,
                        container: crate::fts_index::Container::Fs,
                        zip_entry: String::new(),
                        favorite_id: id,
                        kind: crate::fts_index::IndexKind::Image,
                        mtime: 1,
                        file_size: 1,
                        norms: Default::default(),
                    },
                )
                .unwrap();
            }
        }
        tx.commit().unwrap();
        writer.commit().unwrap();
        fts.reload_reader().unwrap();
        assert_eq!(fts.searcher().num_docs(), 840_464);
        // Keep each fixture exactly aligned: every Ok row has a live document,
        // and Failed rows have none. Fixture mutation/commit/reload is outside
        // the ownership/count timing, with a fresh snapshot for each population.
        let mut previous_failed = 0;
        for failed in [0, 84, 756_418] {
            conn.execute(
                "UPDATE files SET status=CASE WHEN path < ?1 THEN 2 ELSE 0 END",
                [format!("c:/fixture/{failed:07}.jpg")],
            )
            .unwrap();
            for row in previous_failed..failed {
                crate::fts_index::delete_doc(
                    &writer,
                    fts.fields(),
                    &format!("c:/fixture/{row:07}.jpg"),
                );
            }
            writer.commit().unwrap();
            fts.reload_reader().unwrap();
            let searcher = fts.searcher();
            assert_eq!(searcher.num_docs(), 840_464 - failed as u64);
            previous_failed = failed;
            let owner_start = Instant::now();
            let owner_rows = meta.for_each_path_owner(|_, _| {}).unwrap();
            let ownership_ms = owner_start.elapsed().as_secs_f64() * 1000.0;
            let count_start = Instant::now();
            let not_ok_rows = meta.count_not_ok().unwrap();
            let counts = IntegrityCounts::new(owner_rows, not_ok_rows, &searcher).unwrap();
            let integrity_check_ms = count_start.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(counts.not_ok_rows, failed as u64);
            assert_eq!(counts.live_docs, counts.ok_rows);
            assert!(!counts.missing_suspected());
            eprintln!(
                "isolated Rust count fixture: owner_rows={owner_rows} not_ok_rows={not_ok_rows} segments={} live_docs={} ownership_ms={ownership_ms:.3} integrity_check_ms={integrity_check_ms:.3}; microbenchmark only",
                counts.segments, counts.live_docs
            );
        }
    }

    #[test]
    fn startup_integrity_compares_before_orphan_cleanup_deletes_inventory() {
        let tmp = tempfile::tempdir().unwrap();
        let stores = stores(tmp.path());
        stores
            .meta
            .upsert_meta_ok(
                "c:/orphan.jpg",
                Uuid::new_v4(),
                std::path::Path::new("c:/"),
                crate::fts_index::IndexKind::Image,
                1,
                1,
            )
            .unwrap();
        startup_cleanup(&stores, &Configuration::new(&[], Vec::new())).unwrap();
        assert!(stores.meta.get("c:/orphan.jpg").unwrap().is_none());
        assert!(
            stores.meta.tantivy_rebuild_pending().unwrap(),
            "post-cleanup empty counts would have missed the missing orphan"
        );
        assert_eq!(stores.reporter.take_notifications().len(), 1);
    }
    #[test]
    fn startup_skip_policy_survives_latest_configuration_coalescing() {
        let tmp = tempfile::tempdir().unwrap();
        let stores = stores(tmp.path());
        let f = favorite(1, tmp.path().join("images"), true);
        std::fs::create_dir(&f.path).unwrap();
        let fingerprint = indexer_supervisor::fts_scan_fingerprint(
            &f.path,
            f.id,
            &[],
            &indexer_supervisor::fts_scan_extensions(),
        );
        stores
            .meta
            .mark_scanned_once(&crate::metadata_ownership::root_key(&f.path), &fingerprint)
            .unwrap();
        let mut initial = Configuration::new(&[f.clone()], Vec::new());
        initial.skip_offline_change_scan = true;
        let (entered, ready) = mpsc::channel();
        let (release, wait) = crossbeam_channel::bounded(0);
        let checkpoint = Arc::new(move |_: &Configuration, phase| {
            if phase == "before_snapshot" {
                entered.send(()).unwrap();
                wait.recv().unwrap();
            }
        });
        let mut runtime = Runtime::start_inner(stores, initial, Some(checkpoint)).unwrap();
        ready.recv_timeout(Duration::from_secs(60)).unwrap();
        // App adopts the manager and submits current favorites before the worker takes initial.
        runtime.submit(Configuration::new(&[f.clone()], Vec::new()));
        release.send(()).unwrap();
        settled(&runtime);
        initial_done(&runtime);
        assert!(
            runtime.shared.state.lock().unwrap().controls[&f.id]
                .snapshot_stats()
                .initial_scan_skipped
        );
        assert_eq!(
            runtime.place_router().inventory_changes().take(),
            crate::idle_prepare::inventory::Changes::Full
        );
        runtime.shutdown();
    }

    #[test]
    fn configuration_roundtrip_then_normal_stop_cannot_reuse_deleted_fts_scope() {
        for change in ["off", "root", "exclusions"] {
            let tmp = tempfile::tempdir().unwrap();
            let mut stores = stores(tmp.path());
            let f = favorite(1, tmp.path().join("images"), true);
            let nested = f.path.join("nested");
            std::fs::create_dir_all(&nested).unwrap();
            image::RgbImage::new(1, 1)
                .save(f.path.join("a.png"))
                .unwrap();
            image::RgbImage::new(1, 1)
                .save(nested.join("b.png"))
                .unwrap();
            let mut initial = Configuration::new(&[f.clone()], Vec::new());
            initial.skip_offline_change_scan = true;
            let mut runtime = Runtime::start(stores.clone(), initial.clone()).unwrap();
            settled(&runtime);
            initial_done(&runtime);
            let root = root_key(&f.path);
            assert!(stores.meta.scanned_once(&root).unwrap().is_some());
            // Full を ActivityGate で止め、構成変更の purge だけを確定させる。
            stores.gate.set_paused(true);
            let mut away = f.clone();
            let exclusions = match change {
                "off" => {
                    away.auto_index_metadata = false;
                    vec![]
                }
                "root" => {
                    away.path = tmp.path().join("other");
                    std::fs::create_dir(&away.path).unwrap();
                    vec![]
                }
                _ => vec![nested],
            };
            runtime.submit(Configuration::new(&[away], exclusions));
            settled(&runtime);
            assert_eq!(stores.meta.scanned_once(&root).unwrap(), None, "{change}");
            // Rows went away with the change, so the list must not vouch for them.
            assert_eq!(list_mark(tmp.path(), &f.path), None, "{change}");
            runtime.submit(initial.clone());
            settled(&runtime);
            assert!(
                !runtime.shared.state.lock().unwrap().controls[&f.id]
                    .snapshot_stats()
                    .initial_scan_done
            );
            runtime.shutdown();
            drop(runtime);
            stores.meta =
                Arc::new(crate::fts_meta::FtsMetaDb::open_at(&tmp.path().join("meta.db")).unwrap());
            assert_eq!(stores.meta.scanned_once(&root).unwrap(), None);
            stores.gate.set_paused(false);
            let mut restarted = Runtime::start(stores.clone(), initial).unwrap();
            settled(&restarted);
            initial_done(&restarted);
            let stats = restarted.shared.state.lock().unwrap().controls[&f.id].snapshot_stats();
            assert!(!stats.initial_scan_skipped, "{change}");
            assert_eq!(
                stats.last_full_outcome,
                Some(indexer_supervisor::FullScanOutcome::Complete)
            );
            assert_eq!(stores.meta.list_path_owners().unwrap().len(), 2);
            restarted.shutdown();
        }
    }

    #[test]
    fn startup_repair_marker_loss_survives_normal_stop_before_comparison() {
        let tmp = tempfile::tempdir().unwrap();
        let mut stores = stores(tmp.path());
        let f = favorite(1, tmp.path().join("images"), true);
        std::fs::create_dir(&f.path).unwrap();
        let root = root_key(&f.path);
        let old_root = root_key(&tmp.path().join("old"));
        let fingerprint = indexer_supervisor::fts_scan_fingerprint(
            &f.path,
            f.id,
            &[],
            &indexer_supervisor::fts_scan_extensions(),
        );
        stores.meta.mark_scanned_once(&root, &fingerprint).unwrap();
        stores
            .meta
            .mark_scanned_once(&old_root, "old complete")
            .unwrap();
        image::RgbImage::new(1, 1)
            .save(f.path.join("wrong-owner.png"))
            .unwrap();
        let path = crate::search_index_db::normalize_path(&f.path.join("wrong-owner.png"));
        stores
            .meta
            .upsert_meta_ok(
                &path,
                Uuid::from_u128(99),
                &tmp.path().join("old"),
                crate::fts_index::IndexKind::Image,
                1,
                1,
            )
            .unwrap();
        stores.gate.set_paused(true);
        let mut initial = Configuration::new(&[f.clone()], vec![]);
        initial.skip_offline_change_scan = true;
        let mut runtime = Runtime::start(stores.clone(), initial.clone()).unwrap();
        settled(&runtime);
        assert_eq!(stores.meta.scanned_once(&root).unwrap(), None);
        assert_eq!(stores.meta.scanned_once(&old_root).unwrap(), None);
        // The migrated mark is only a candidate until the place starts.
        let deadline = Instant::now() + Duration::from_secs(60);
        while list_mark(tmp.path(), &f.path).is_none() {
            assert!(Instant::now() < deadline, "place did not start");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(stores.meta.scanned_once(&root).unwrap(), None);
        runtime.shutdown();
        drop(runtime);
        stores.meta =
            Arc::new(crate::fts_meta::FtsMetaDb::open_at(&tmp.path().join("meta.db")).unwrap());
        stores.gate.set_paused(false);
        let mut restarted = Runtime::start(stores.clone(), initial.clone()).unwrap();
        settled(&restarted);
        initial_done(&restarted);
        assert!(
            restarted.shared.state.lock().unwrap().controls[&f.id]
                .snapshot_stats()
                .initial_scan_skipped
        );
        assert_eq!(stores.meta.get(&path).unwrap().unwrap().favorite_id, f.id);
        restarted.shutdown();
        stores
            .meta
            .upsert_meta_ok(
                &path,
                Uuid::from_u128(99),
                &tmp.path().join("old"),
                crate::fts_index::IndexKind::Image,
                1,
                1,
            )
            .unwrap();
        let mut third = Runtime::start(stores.clone(), initial).unwrap();
        settled(&third);
        initial_done(&third);
        assert!(
            third.shared.state.lock().unwrap().controls[&f.id]
                .snapshot_stats()
                .initial_scan_skipped
        );
        assert_eq!(stores.meta.get(&path).unwrap().unwrap().favorite_id, f.id);
        third.shutdown();
    }

    #[test]
    fn shared_full_check_waits_for_first_similar_configuration_adoption() {
        let tmp = tempfile::tempdir().unwrap();
        let similar = crate::similar_index::SimilarIndexManager::new(tmp.path().join("similar"));
        let mut stores = stores(tmp.path());
        stores.similar = Some(similar.notifier());
        stores.gate.set_paused(true);
        let mut f = favorite(1, tmp.path().join("images"), true);
        f.auto_index_similar = true;
        std::fs::create_dir(&f.path).unwrap();
        image::RgbImage::new(2, 2)
            .save(f.path.join("a.png"))
            .unwrap();
        let mut config = Configuration::new(&[f.clone()], Vec::new());
        config.similar_passwords = Some(crate::pdf_passwords::PdfPasswordStore::empty_for_test());
        let (entered, ready) = mpsc::channel();
        let (release, wait) = crossbeam_channel::bounded(0);
        let checkpoint = Arc::new(move |_: &Configuration, phase| {
            if phase == "snapshot" {
                entered.send(()).unwrap();
                wait.recv().unwrap();
            }
        });
        let mut runtime = Runtime::start_inner(stores.clone(), config, Some(checkpoint)).unwrap();
        ready.recv_timeout(Duration::from_secs(60)).unwrap();
        assert!(similar.notifier().password_snapshot().is_none());
        runtime.request_full_check();
        runtime.request_full_check();
        assert_eq!(similar.full_check_request_count_for_test(), 0);
        release.send(()).unwrap();
        runtime.wait_full_check_dispatched_for_test();
        assert!(similar.notifier().password_snapshot().is_some());
        assert_eq!(similar.full_check_request_count_for_test(), 1);
        *runtime.shared.gate.lock().unwrap() = None;
        stores.gate.set_paused(false);
        settled(&runtime);
        initial_done(&runtime);
        let deadline = Instant::now() + Duration::from_secs(60);
        while !matches!(
            similar.progress(),
            crate::similar_index::IndexProgress::Complete(_)
        ) {
            assert!(
                Instant::now() < deadline,
                "manual similar full did not complete"
            );
            std::thread::yield_now();
        }
        assert!(similar.reconcile_job_counts_for_test().0 >= 1);
        runtime.shutdown();
    }

    #[test]
    fn full_check_before_adoption_coalesces_and_is_accepted_while_paused() {
        let tmp = tempfile::tempdir().unwrap();
        let stores = stores(tmp.path());
        stores.gate.set_paused(true);
        let mut runtime =
            Runtime::start(stores.clone(), Configuration::new(&[], Vec::new())).unwrap();
        settled(&runtime);
        let (entered, ready) = mpsc::channel();
        let (release, wait) = crossbeam_channel::bounded(0);
        *runtime.shared.gate.lock().unwrap() = Some(Arc::new(move |_, phase| {
            if phase == "joined" {
                entered.send(()).unwrap();
                wait.recv().unwrap();
            }
        }));
        let f = favorite(1, tmp.path().join("images"), true);
        std::fs::create_dir(&f.path).unwrap();
        std::fs::write(f.path.join("a.jpg"), b"image").unwrap();
        runtime.submit(Configuration::new(&[f.clone()], Vec::new()));
        ready.recv_timeout(Duration::from_secs(60)).unwrap();
        runtime.request_full_check();
        runtime.request_full_check();
        assert!(runtime.shared.state.lock().unwrap().controls.is_empty());
        release.send(()).unwrap();
        settled(&runtime);
        // The worker dispatches the check just after it reports the configuration.
        runtime.wait_full_check_dispatched_for_test();
        {
            let view = runtime.shared.state.lock().unwrap();
            assert_eq!(view.full_check_dispatched, 1);
            assert!(view.controls.contains_key(&f.id));
        }
        assert!(stores.meta.list_path_owners().unwrap().is_empty());
        *runtime.shared.gate.lock().unwrap() = None;
        stores.gate.set_paused(false);
        initial_done(&runtime);
        runtime.shutdown();
        assert!(
            stores
                .meta
                .get(&crate::search_index_db::normalize_path(
                    &f.path.join("a.jpg")
                ))
                .unwrap()
                .is_some()
        );
    }
    #[test]
    fn fixed_snapshot_coalesces_later_requests_and_join_precedes_spawn() {
        let tmp = tempfile::tempdir().unwrap();
        let stores = stores(tmp.path());
        let mut runtime = Runtime::start(stores, Configuration::new(&[], Vec::new())).unwrap();
        settled(&runtime);
        let (entered, rx) = mpsc::channel();
        let (release, wait) = crossbeam_channel::bounded(0);
        *runtime.shared.gate.lock().unwrap() = Some(Arc::new(move |c, phase| {
            if phase == "joined" {
                entered
                    .send(c.favorites.first().map(|f| f.name.clone()))
                    .unwrap();
                wait.recv().unwrap();
            }
        }));
        let first = favorite(1, tmp.path().join("first"), true);
        std::fs::create_dir(&first.path).unwrap();
        let (first_started, first_start) = crossbeam_channel::bounded(1);
        crate::file_list_supervisor::set_watch_start_hook(
            &first.path,
            Arc::new(move || {
                first_started.send(()).unwrap();
            }),
        );
        runtime.submit(Configuration::new(&[first.clone()], Vec::new()));
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(60)).unwrap(),
            Some("1".into())
        );
        assert!(runtime.shared.state.lock().unwrap().controls.is_empty());
        let middle = favorite(2, tmp.path().join("middle"), true);
        let last = favorite(3, tmp.path().join("last"), true);
        std::fs::create_dir(&last.path).unwrap();
        runtime.submit(Configuration::new(&[middle], Vec::new()));
        runtime.submit(Configuration::new(&[last.clone()], Vec::new()));
        release.send(()).unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(60)).unwrap(),
            Some("3".into())
        );
        assert!(runtime.shared.state.lock().unwrap().controls.is_empty());
        release.send(()).unwrap();
        settled(&runtime);
        assert!(
            runtime
                .shared
                .state
                .lock()
                .unwrap()
                .controls
                .contains_key(&last.id)
        );
        assert!(
            matches!(
                first_start.try_recv(),
                Err(crossbeam_channel::TryRecvError::Empty)
            ),
            "an intermediate configuration must never create its worker"
        );
        *runtime.shared.gate.lock().unwrap() = None;
        runtime.shutdown();
    }
    #[test]
    fn coalesced_similar_off_on_keeps_unrelated_watch_ready() {
        let tmp = tempfile::tempdir().unwrap();
        let mut f = favorite(1, tmp.path().join("f"), false);
        f.auto_index_similar = true;
        let mut other = favorite(2, tmp.path().join("other"), true);
        for root in [&f.path, &other.path] {
            std::fs::create_dir_all(root).unwrap();
        }
        let similar = crate::similar_index::SimilarIndexManager::new(tmp.path().join("similar"));
        let notifier = similar.notifier();
        let mut stores = stores(tmp.path());
        stores.similar = Some(notifier.clone());
        let config = |favorites: &[FavoriteEntry]| {
            let mut config = Configuration::new(favorites, Vec::new());
            config.similar_passwords =
                Some(crate::pdf_passwords::PdfPasswordStore::empty_for_test());
            config
        };
        let mut runtime = Runtime::start(stores, config(&[f.clone(), other.clone()])).unwrap();
        settled(&runtime);
        initial_done(&runtime);
        let deadline = Instant::now() + Duration::from_secs(60);
        while !notifier.watch_is_ready_for_test(f.id)
            || !matches!(
                similar.progress(),
                crate::similar_index::IndexProgress::Complete(_)
            )
        {
            assert!(
                Instant::now() < deadline,
                "initial similar watcher not Ready"
            );
            std::thread::yield_now();
        }
        assert!(
            !runtime
                .shared
                .state
                .lock()
                .unwrap()
                .controls
                .contains_key(&f.id)
        );
        let before_full = similar.reconcile_job_counts_for_test().0;
        let (entered, rx) = mpsc::channel();
        let (release, wait) = crossbeam_channel::bounded(0);
        let hold_once = Arc::new(std::sync::atomic::AtomicBool::new(true));
        *runtime.shared.gate.lock().unwrap() = Some(Arc::new(move |_, phase| {
            if phase == "joined" && hold_once.swap(false, std::sync::atomic::Ordering::AcqRel) {
                entered.send(()).unwrap();
                wait.recv().unwrap();
            }
        }));
        other.auto_index_metadata = false;
        runtime.submit(config(&[f.clone(), other.clone()]));
        rx.recv_timeout(Duration::from_secs(60)).unwrap();
        let mut off = f.clone();
        off.auto_index_similar = false;
        runtime.submit(config(&[off, other.clone()]));
        runtime.submit(config(&[f.clone(), other]));
        assert!(
            notifier.watch_is_ready_for_test(f.id),
            "pending snapshots must not configure similar"
        );
        release.send(()).unwrap();
        settled(&runtime);
        assert!(
            !runtime
                .shared
                .state
                .lock()
                .unwrap()
                .controls
                .contains_key(&f.id)
        );
        assert_eq!(
            similar.reconcile_job_counts_for_test().0,
            before_full,
            "unrelated place must retain its registration without a new repair Full"
        );
        assert!(notifier.watch_is_ready_for_test(f.id));
        let mut aliased = runtime.shared.state.lock().unwrap().favorites.clone();
        let changed = aliased
            .iter_mut()
            .find(|favorite| favorite.id == f.id)
            .unwrap();
        changed.path.push("");
        assert_ne!(
            crate::search_index_db::normalize_path(&changed.path),
            crate::search_index_db::normalize_path(&f.path)
        );
        runtime.submit(config(&aliased));
        settled(&runtime);
        assert!(
            !runtime
                .shared
                .state
                .lock()
                .unwrap()
                .controls
                .contains_key(&f.id)
        );
        let deadline = Instant::now() + Duration::from_secs(60);
        while !notifier.watch_is_ready_for_test(f.id)
            || similar.reconcile_job_counts_for_test().0 <= before_full
        {
            assert!(
                Instant::now() < deadline,
                "aliased similar watcher not Ready"
            );
            std::thread::yield_now();
        }
        *runtime.shared.gate.lock().unwrap() = None;
        runtime.shutdown();
    }
    #[test]
    fn shutdown_during_file_list_migration_rolls_back_and_restarts_with_walk() {
        use crate::file_list_db::FileListDb;
        use crate::file_list_migration::{MIGRATED, set_checkpoint_hook};

        let tmp = tempfile::tempdir().unwrap();
        let f = favorite(1, tmp.path().join("photos"), true);
        std::fs::create_dir(&f.path).unwrap();
        let live = f.path.join("live.png");
        image::RgbImage::new(2, 2).save(&live).unwrap();
        let live_key = crate::search_index_db::normalize_path(&live);
        let root = crate::search_index_db::normalize_path(&f.path);
        let initial_stores = stores(tmp.path());
        let paths: Vec<_> = (0..259)
            .map(|i| format!("{root}/legacy-{i:04}.png"))
            .collect();
        for path in &paths {
            initial_stores
                .meta
                .upsert_meta_ok(
                    path,
                    f.id,
                    &f.path,
                    crate::fts_index::IndexKind::Image,
                    1,
                    1,
                )
                .unwrap();
        }
        seed_documents(&initial_stores, paths.into_iter().map(|path| (path, f.id)));

        let (entered, checkpoints) = crossbeam_channel::unbounded();
        let (release, wait) = crossbeam_channel::bounded(1);
        set_checkpoint_hook(
            initial_stores.meta.database_path().unwrap(),
            Arc::new(move |copied| {
                entered.send(copied).unwrap();
                if copied == 256 {
                    wait.recv_timeout(Duration::from_secs(10)).unwrap();
                }
            }),
        );
        let initial = Configuration::new(&[f.clone()], vec![]);
        let mut runtime = Runtime::start(initial_stores, initial.clone()).unwrap();
        assert_eq!(
            checkpoints.recv_timeout(Duration::from_secs(60)).unwrap(),
            256
        );
        runtime.signal_shutdown();
        release.send(()).unwrap();
        assert!(runtime.shutdown_worker(), "runtime must join its worker");
        assert!(
            checkpoints.try_iter().next().is_none(),
            "copied another batch"
        );
        assert!(runtime.place_router().workers_for_test().is_empty());
        drop(runtime);

        let list_path = tmp.path().join("file_list.db");
        let list = FileListDb::open_at(&list_path).unwrap();
        {
            let conn = rusqlite::Connection::open_with_flags(
                &list_path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .unwrap();
            assert_eq!(
                conn.query_row("SELECT COUNT(*) FROM list_files", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        let scope = crate::metadata_ownership::OwnedRange {
            root,
            exclusions: vec![],
        };
        assert!(list.walked(&f.path).unwrap().is_none());
        assert_eq!(list.state(MIGRATED).unwrap().as_deref(), Some("1"));
        assert!(!tmp.path().join("file_list.db.rebuild").exists());
        drop(list);

        let mut restarted = Runtime::start(stores(tmp.path()), initial).unwrap();
        settled(&restarted);
        initial_done(&restarted);
        let router = restarted.place_router();
        let deadline = Instant::now() + Duration::from_secs(60);
        while router.list_state(&f.path) != crate::idle_prepare::inventory::ListState::Ready {
            assert!(Instant::now() < deadline, "list walk did not finish");
            std::thread::yield_now();
        }
        let list = FileListDb::open_at(&list_path).unwrap();
        let rows = list.read_range(&scope).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, live_key);
        assert!(rows[0].body_mtime_ms.is_some());
        assert!(list.walked(&f.path).unwrap().is_some());
        assert_eq!(list.state(MIGRATED).unwrap().as_deref(), Some("1"));
        assert!(
            !restarted.shared.state.lock().unwrap().controls[&f.id]
                .snapshot_stats()
                .initial_scan_skipped
        );
        assert!(restarted.shutdown_worker());
    }

    #[test]
    fn shutdown_during_worker_owned_join_cannot_respawn() {
        let tmp = tempfile::tempdir().unwrap();
        let old = favorite(1, tmp.path().join("old"), true);
        std::fs::create_dir(&old.path).unwrap();
        let stores = stores(tmp.path());
        let writer = Arc::downgrade(&stores.writer);
        let fts = Arc::downgrade(&stores.fts);
        let mut runtime =
            Runtime::start(stores, Configuration::new(&[old.clone()], Vec::new())).unwrap();
        settled(&runtime);
        let control = runtime.shared.state.lock().unwrap().controls[&old.id].clone();
        let (entered, rx) = mpsc::channel();
        let (release, wait) = crossbeam_channel::bounded(0);
        *runtime.shared.gate.lock().unwrap() = Some(Arc::new(move |_, phase| {
            if phase == "joining" {
                entered.send(()).unwrap();
                wait.recv().unwrap();
            }
        }));
        runtime.submit(Configuration::new(
            &[favorite(1, tmp.path().join("x"), true)],
            Vec::new(),
        ));
        rx.recv_timeout(Duration::from_secs(60)).unwrap();
        assert!(control.same_instance(&runtime.shared.state.lock().unwrap().controls[&old.id]));
        runtime.signal_shutdown();
        assert!(control.is_cancelled());
        let stopping = Instant::now();
        runtime.shutdown();
        assert!(
            stopping.elapsed() < Duration::from_secs(6),
            "shutdown must detach the blocked reconfiguration worker"
        );
        release.send(()).unwrap();
        // Shutdown leaves the group join early, so the display-only control stays
        // listed. The stores are released only when the reconfiguration worker and
        // every index worker have ended and nothing can write any more.
        extra_wait_for_store_release(writer, fts);
        let view = runtime.shared.state.lock().unwrap();
        assert!(
            view.controls.values().all(|c| c.same_instance(&control)),
            "shutdown must not start a replacement"
        );
        assert!(
            view.place_router.workers_for_test().is_empty(),
            "no place worker may stay reachable"
        );
    }
    #[test]
    fn startup_cleanup_returns_current_owner_roots_and_removes_orphans() {
        let tmp = tempfile::tempdir().unwrap();
        let stores = stores(tmp.path());
        let outer = favorite(1, PathBuf::from("c:/photos"), true);
        let inner = favorite(2, PathBuf::from("c:/photos/inner"), true);
        let mut documents = Vec::new();
        for (p, id) in [
            ("c:/photos/inner/x.jpg", outer.id),
            ("d:/orphan.jpg", Uuid::new_v4()),
        ] {
            stores
                .meta
                .upsert_meta_ok(
                    p,
                    id,
                    std::path::Path::new("c:/photos"),
                    crate::fts_index::IndexKind::Image,
                    1,
                    1,
                )
                .unwrap();
            documents.push((p.into(), id));
        }
        seed_documents(&stores, documents);
        let config = Configuration::new(&[outer, inner], Vec::new());
        assert_eq!(
            startup_cleanup(&stores, &config).unwrap(),
            HashSet::from(["c:/photos/inner".into()])
        );
        assert!(stores.meta.list_path_owners().unwrap().is_empty());
        assert_eq!(stores.fts.searcher().num_docs(), 0);
        assert!(!stores.meta.tantivy_rebuild_pending().unwrap());
        assert!(stores.reporter.take_notifications().is_empty());
    }
    #[test]
    fn startup_cleanup_streams_valid_rows_without_collecting_them() {
        let tmp = tempfile::tempdir().unwrap();
        let stores = stores(tmp.path());
        let f = favorite(1, PathBuf::from("c:/photos"), true);
        for i in 0..1000 {
            stores
                .meta
                .upsert_meta_ok(
                    &format!("c:/photos/{i}.jpg"),
                    f.id,
                    &f.path,
                    crate::fts_index::IndexKind::Image,
                    1,
                    1,
                )
                .unwrap();
        }
        seed_documents(
            &stores,
            (0..1000).map(|i| (format!("c:/photos/{i}.jpg"), f.id)),
        );
        stores
            .meta
            .mark_scanned_once("c:/photos", "complete")
            .unwrap();
        let config = Configuration::new(&[f], Vec::new());
        let targets = collect_startup_cleanup_targets(&stores.meta, &config).unwrap();
        assert_eq!(targets.owner_rows, 1000);
        assert_eq!(
            targets.paths.capacity(),
            0,
            "valid rows must not be retained"
        );
        assert!(targets.roots.is_empty());
        assert!(startup_cleanup(&stores, &config).unwrap().is_empty());
        assert_eq!(
            stores
                .meta
                .count_ok_grouped_by_favorite()
                .unwrap()
                .values()
                .sum::<u64>(),
            1000
        );
        assert_eq!(
            stores.meta.scanned_once("c:/photos").unwrap().as_deref(),
            Some("complete")
        );
        assert_eq!(stores.fts.searcher().num_docs(), 1000);
        assert!(!stores.meta.tantivy_rebuild_pending().unwrap());
        assert!(stores.reporter.take_notifications().is_empty());
    }

    #[test]
    fn startup_cleanup_collects_only_invalid_paths_and_current_owners() {
        let tmp = tempfile::tempdir().unwrap();
        let stores = stores(tmp.path());
        let outer = favorite(1, PathBuf::from("c:/photos"), true);
        let inner = favorite(2, PathBuf::from("c:/photos/inner"), true);
        let off = favorite(3, PathBuf::from("d:/off"), false);
        let valid = ["c:/photos/valid.jpg", "c:/photos/private2/valid.jpg"];
        let invalid = [
            "c:/photos/inner/wrong-owner.jpg",
            "c:/photos/invalid-id.jpg",
            "c:/photos/private/excluded.jpg",
            "d:/off/x.jpg",
            "e:/orphan.jpg",
        ];
        let mut documents = Vec::new();
        for (path, id, root) in valid
            .iter()
            .map(|p| (*p, outer.id, &outer.path))
            .chain(invalid.iter().map(|p| match *p {
                "d:/off/x.jpg" => (*p, off.id, &off.path),
                "e:/orphan.jpg" => (*p, Uuid::nil(), &outer.path),
                _ => (*p, outer.id, &outer.path),
            }))
            .chain(std::iter::once((
                "c:/photos/inner/valid.jpg",
                inner.id,
                &inner.path,
            )))
        {
            stores
                .meta
                .upsert_meta_ok(path, id, root, crate::fts_index::IndexKind::Image, 1, 1)
                .unwrap();
            documents.push((path.into(), id));
        }
        seed_documents(&stores, documents);
        rusqlite::Connection::open(tmp.path().join("meta.db"))
            .unwrap()
            .execute(
                "UPDATE files SET favorite_id='invalid UUID' WHERE path='c:/photos/invalid-id.jpg'",
                [],
            )
            .unwrap();
        let config = Configuration::new(&[outer, inner, off], vec!["c:/photos/private".into()]);
        let targets = collect_startup_cleanup_targets(&stores.meta, &config).unwrap();
        assert_eq!(targets.owner_rows, 8);
        assert_eq!(
            targets
                .paths
                .iter()
                .map(String::as_str)
                .collect::<HashSet<_>>(),
            HashSet::from(invalid)
        );
        assert_eq!(
            targets.roots,
            HashSet::from(["c:/photos".into(), "c:/photos/inner".into()])
        );
        assert_eq!(startup_cleanup(&stores, &config).unwrap(), targets.roots);
        assert_eq!(stores.meta.list_path_owners().unwrap().len(), 3);
        assert_eq!(stores.fts.searcher().num_docs(), 3);
        assert!(!stores.meta.tantivy_rebuild_pending().unwrap());
        assert!(stores.reporter.take_notifications().is_empty());
    }
    #[test]
    fn startup_cleanup_read_failure_does_not_delete_collected_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let stores = stores(tmp.path());
        let id = Uuid::new_v4();
        for path in ["c:/x/orphan.jpg", "c:/x/invalid-text.jpg"] {
            stores
                .meta
                .upsert_meta_ok(
                    path,
                    id,
                    std::path::Path::new("c:/x"),
                    crate::fts_index::IndexKind::Image,
                    1,
                    1,
                )
                .unwrap();
        }
        seed_documents(
            &stores,
            ["c:/x/orphan.jpg", "c:/x/invalid-text.jpg"].map(|path| (path.into(), id)),
        );
        let conn = rusqlite::Connection::open(tmp.path().join("meta.db")).unwrap();
        // TEXT sorts before BLOB in the covering index: an orphan is collected before failure.
        conn.execute(
            "UPDATE files SET favorite_id=x'ff' WHERE path='c:/x/invalid-text.jpg'",
            [],
        )
        .unwrap();
        stores.meta.mark_scanned_once("c:/x", "complete").unwrap();
        assert!(startup_cleanup(&stores, &Configuration::new(&[], Vec::new())).is_err());
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM files", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            2
        );
        assert!(has_doc(&stores, "c:/x/orphan.jpg"));
        assert!(has_doc(&stores, "c:/x/invalid-text.jpg"));
        assert_eq!(stores.meta.scanned_once("c:/x").unwrap(), None);
        assert!(stores.meta.tantivy_rebuild_pending().unwrap());
        assert_eq!(
            stores.reporter.take_notifications(),
            vec![crate::fts_integrity::UPDATE_FAILURE_NOTICE]
        );
    }
    #[test]
    fn cleanup_failure_sets_rebuild_pending_and_notifies_without_runtime_wipe() {
        let tmp = tempfile::tempdir().unwrap();
        let stores = stores(tmp.path());
        let id = Uuid::new_v4();
        stores
            .meta
            .upsert_meta_ok(
                "c:/x.jpg",
                id,
                std::path::Path::new("c:/"),
                crate::fts_index::IndexKind::Image,
                1,
                1,
            )
            .unwrap();
        seed_documents(&stores, [("c:/x.jpg".into(), id)]);
        let mut runtime =
            Runtime::start(stores.clone(), Configuration::new(&[], Vec::new())).unwrap();
        settled(&runtime);
        assert!(!stores.meta.tantivy_rebuild_pending().unwrap());
        assert!(stores.reporter.take_notifications().is_empty());
        stores
            .meta
            .upsert_meta_ok(
                "c:/retained.jpg",
                id,
                std::path::Path::new("c:/"),
                crate::fts_index::IndexKind::Image,
                1,
                1,
            )
            .unwrap();
        seed_documents(&stores, [("c:/retained.jpg".into(), id)]);
        cleanup_failure(&stores, &"injected cleanup failure");
        assert!(stores.meta.tantivy_rebuild_pending().unwrap());
        assert!(stores.meta.get("c:/retained.jpg").unwrap().is_some());
        assert!(has_doc(&stores, "c:/retained.jpg"));
        assert_eq!(stores.reporter.take_notifications().len(), 1);
        runtime.shutdown();
    }
    #[test]
    fn overlap_edits_restart_only_the_group_and_common_exclusions_restart_all() {
        let tmp = tempfile::tempdir().unwrap();
        let outer = favorite(1, tmp.path().join("outer"), true);
        let unrelated = favorite(2, tmp.path().join("other"), true);
        let inner = favorite(3, outer.path.join("inner"), true);
        for f in [&outer, &unrelated, &inner] {
            std::fs::create_dir_all(&f.path).unwrap();
        }
        let mut runtime = Runtime::start(
            stores(tmp.path()),
            Configuration::new(&[outer.clone(), unrelated.clone()], Vec::new()),
        )
        .unwrap();
        settled(&runtime);
        let before = runtime.shared.state.lock().unwrap().controls.clone();
        runtime.submit(Configuration::new(
            &[outer.clone(), unrelated.clone(), inner.clone()],
            Vec::new(),
        ));
        settled(&runtime);
        let added = runtime.shared.state.lock().unwrap().controls.clone();
        assert!(!before[&outer.id].same_instance(&added[&outer.id]));
        assert!(before[&unrelated.id].same_instance(&added[&unrelated.id]));
        let mut off = inner.clone();
        off.auto_index_metadata = false;
        runtime.submit(Configuration::new(
            &[outer.clone(), unrelated.clone(), off],
            Vec::new(),
        ));
        settled(&runtime);
        let disabled = runtime.shared.state.lock().unwrap().controls.clone();
        assert!(!added[&outer.id].same_instance(&disabled[&outer.id]));
        assert!(added[&unrelated.id].same_instance(&disabled[&unrelated.id]));
        runtime.submit(Configuration::new(
            &[outer.clone(), unrelated.clone()],
            Vec::new(),
        ));
        settled(&runtime);
        let removed = runtime.shared.state.lock().unwrap().controls.clone();
        // Unlike the published version, removing an all-off favorite is a no-op (§6).
        assert!(disabled[&outer.id].same_instance(&removed[&outer.id]));
        assert!(disabled[&unrelated.id].same_instance(&removed[&unrelated.id]));
        runtime.submit(Configuration::new(
            &[outer.clone(), unrelated.clone(), inner.clone()],
            Vec::new(),
        ));
        settled(&runtime);
        let readded = runtime.shared.state.lock().unwrap().controls.clone();
        assert!(!removed[&outer.id].same_instance(&readded[&outer.id]));
        assert!(removed[&unrelated.id].same_instance(&readded[&unrelated.id]));
        assert!(readded.contains_key(&inner.id));
        runtime.submit(Configuration::new(
            &[outer.clone(), unrelated.clone()],
            Vec::new(),
        ));
        settled(&runtime);
        let active_removed = runtime.shared.state.lock().unwrap().controls.clone();
        assert!(!readded[&outer.id].same_instance(&active_removed[&outer.id]));
        assert!(readded[&unrelated.id].same_instance(&active_removed[&unrelated.id]));
        assert!(!active_removed.contains_key(&inner.id));
        runtime.submit(Configuration::new(
            &[outer.clone(), unrelated.clone()],
            vec![outer.path.join("private")],
        ));
        settled(&runtime);
        let excluded = runtime.shared.state.lock().unwrap().controls.clone();
        assert!(!active_removed[&outer.id].same_instance(&excluded[&outer.id]));
        assert!(!active_removed[&unrelated.id].same_instance(&excluded[&unrelated.id]));
        runtime.shutdown();
    }
    #[test]
    fn smaller_uuid_takes_duplicate_root_and_reorder_rename_preserve_controls() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("photos");
        std::fs::create_dir(&root).unwrap();
        let loser = favorite(9, root.clone(), true);
        let winner = favorite(1, root, true);
        let mut runtime = Runtime::start(
            stores(tmp.path()),
            Configuration::new(&[loser.clone()], Vec::new()),
        )
        .unwrap();
        settled(&runtime);
        runtime.submit(Configuration::new(
            &[loser.clone(), winner.clone()],
            Vec::new(),
        ));
        settled(&runtime);
        let before = runtime.shared.state.lock().unwrap().controls.clone();
        assert!(!before.contains_key(&loser.id));
        assert!(before.contains_key(&winner.id));
        let mut renamed = winner.clone();
        renamed.name = "renamed".into();
        runtime.submit(Configuration::new(&[renamed, loser], Vec::new()));
        settled(&runtime);
        assert!(
            before[&winner.id]
                .same_instance(&runtime.shared.state.lock().unwrap().controls[&winner.id])
        );
        runtime.shutdown();
    }
    #[test]
    fn sqlite_cleanup_failure_still_respawns_and_marks_next_start_rebuild() {
        let tmp = tempfile::tempdir().unwrap();
        let stores = stores(tmp.path());
        let root = tmp.path().join("photos");
        std::fs::create_dir(&root).unwrap();
        let on = favorite(1, root.clone(), true);
        let mut runtime = Runtime::start(
            stores.clone(),
            Configuration::new(&[on.clone()], Vec::new()),
        )
        .unwrap();
        settled(&runtime);
        // The first comparison removes rows that no file backs, so it must be over.
        initial_done(&runtime);
        let excluded = root.join("private");
        let key = crate::search_index_db::normalize_path(&excluded.join("old.jpg"));
        stores
            .meta
            .upsert_meta_ok(&key, on.id, &root, crate::fts_index::IndexKind::Image, 1, 1)
            .unwrap();
        let sql = rusqlite::Connection::open(tmp.path().join("meta.db")).unwrap();
        sql.execute_batch("CREATE TRIGGER fail_cleanup BEFORE DELETE ON files BEGIN SELECT RAISE(FAIL, 'injected cleanup failure'); END;").unwrap();
        assert!(stores.meta.get(&key).unwrap().is_some());
        runtime.submit(Configuration::new(&[on.clone()], vec![excluded]));
        settled(&runtime);
        assert!(
            runtime
                .shared
                .state
                .lock()
                .unwrap()
                .controls
                .contains_key(&on.id)
        );
        assert!(!stores.reporter.take_notifications().is_empty());
        assert!(stores.meta.tantivy_rebuild_pending().unwrap());
        runtime.shutdown();
    }
    #[test]
    fn root_change_purges_tantivy_only_old_root_document_through_manager() {
        let tmp = tempfile::tempdir().unwrap();
        let stores = stores(tmp.path());
        let mut f = favorite(1, tmp.path().join("old"), true);
        std::fs::create_dir(&f.path).unwrap();
        let mut runtime =
            Runtime::start(stores.clone(), Configuration::new(&[f.clone()], Vec::new())).unwrap();
        settled(&runtime);
        initial_done(&runtime);
        let key = crate::search_index_db::normalize_path(&f.path.join("ghost.jpg"));
        let doc = crate::fts_index::IndexDoc {
            display_path: key.clone(),
            path: key.clone(),
            container: crate::fts_index::Container::Fs,
            zip_entry: String::new(),
            favorite_id: f.id,
            kind: crate::fts_index::IndexKind::Image,
            mtime: 1,
            file_size: 1,
            norms: Default::default(),
        };
        stores
            .writer
            .batch(
                vec![doc],
                Vec::new(),
                true,
                true,
                crate::fts_writer_dispatcher::WriterPriority::Background,
            )
            .unwrap();
        assert!(has_doc(&stores, &key));
        assert!(stores.meta.get(&key).unwrap().is_none());
        f.path = tmp.path().join("new");
        std::fs::create_dir(&f.path).unwrap();
        runtime.submit(Configuration::new(&[f], Vec::new()));
        settled(&runtime);
        assert!(!has_doc(&stores, &key));
        runtime.shutdown();
    }
    #[test]
    fn broadened_common_exclusion_removes_submitted_unapplied_batch() {
        let tmp = tempfile::tempdir().unwrap();
        let stores = stores(tmp.path());
        let f = favorite(1, tmp.path().join("photos"), true);
        let excluded = f.path.join("private");
        std::fs::create_dir_all(&excluded).unwrap();
        let mut runtime =
            Runtime::start(stores.clone(), Configuration::new(&[f.clone()], Vec::new())).unwrap();
        settled(&runtime);
        initial_done(&runtime);
        let key = crate::search_index_db::normalize_path(&excluded.join("ghost.jpg"));
        let doc = crate::fts_index::IndexDoc {
            display_path: key.clone(),
            path: key.clone(),
            container: crate::fts_index::Container::Fs,
            zip_entry: String::new(),
            favorite_id: f.id,
            kind: crate::fts_index::IndexKind::Image,
            mtime: 1,
            file_size: 1,
            norms: Default::default(),
        };
        let (submitted, release) = stores.writer.test_gate_next_batch();
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let writer = Arc::clone(&stores.writer);
        let pending = std::thread::spawn(move || {
            writer.batch_cancellable(
                vec![doc],
                Vec::new(),
                true,
                true,
                crate::fts_writer_dispatcher::WriterPriority::Background,
                &worker_cancel,
            )
        });
        submitted.recv_timeout(Duration::from_secs(60)).unwrap();
        cancel.store(true, std::sync::atomic::Ordering::Release);
        release.send(()).unwrap();
        assert!(!pending.join().unwrap().unwrap());
        assert!(stores.meta.get(&key).unwrap().is_none());
        runtime.submit(Configuration::new(&[f], vec![excluded]));
        settled(&runtime);
        initial_done(&runtime);
        assert!(!has_doc(&stores, &key));
        assert!(stores.meta.get(&key).unwrap().is_none());
        runtime.shutdown();
    }
    #[test]
    fn broadened_common_exclusion_removes_sqlite_and_tantivy_rows() {
        let tmp = tempfile::tempdir().unwrap();
        let stores = stores(tmp.path());
        let f = favorite(1, tmp.path().join("photos"), true);
        let excluded = f.path.join("private");
        std::fs::create_dir_all(&excluded).unwrap();
        let path = excluded.join("old.png");
        image::RgbImage::new(2, 2).save(&path).unwrap();
        let key = crate::search_index_db::normalize_path(&path);
        let mut runtime =
            Runtime::start(stores.clone(), Configuration::new(&[f.clone()], Vec::new())).unwrap();
        settled(&runtime);
        initial_done(&runtime);
        assert!(stores.meta.get(&key).unwrap().is_some());
        assert!(has_doc(&stores, &key));
        runtime.submit(Configuration::new(&[f], vec![excluded]));
        settled(&runtime);
        initial_done(&runtime);
        assert!(path.exists());
        assert!(stores.meta.get(&key).unwrap().is_none());
        assert!(!has_doc(&stores, &key));
        runtime.shutdown();
    }
    #[test]
    fn caption_removed_cleanup_runs_once_after_initial_configuration() {
        let temp = tempfile::tempdir().unwrap();
        let stores = stores(temp.path());
        crate::ai_caption_db::CaptionDb::open_at(
            &stores
                .derived_text_paths
                .path(crate::derived_text::DerivedTextKind::Caption),
        )
        .unwrap();
        let conn = rusqlite::Connection::open(
            &stores
                .derived_text_paths
                .path(crate::derived_text::DerivedTextKind::Caption),
        )
        .unwrap();
        let root = temp.path().join("disabled");
        let inside = format!("{}/removed.jpg", root_key(&root));
        conn.execute("INSERT INTO caption_removed VALUES (?1, 1)", [&inside])
            .unwrap();
        conn.execute(
            "INSERT INTO caption_removed VALUES ('c:/outside/old.jpg',2)",
            [],
        )
        .unwrap();
        let favorite = favorite(98, root, false);
        let mut runtime = Runtime::start(
            stores,
            Configuration::new(std::slice::from_ref(&favorite), vec![]),
        )
        .unwrap();
        settled(&runtime);
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM caption_removed", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 1, "disabled favorite retains its tombstones");
        let kept: String = conn
            .query_row("SELECT item_key FROM caption_removed", [], |r| r.get(0))
            .unwrap();
        assert_eq!(kept, inside);
        conn.execute(
            "INSERT INTO caption_removed VALUES ('c:/outside/new.jpg',3)",
            [],
        )
        .unwrap();
        runtime.submit(Configuration::new(&[favorite], vec![]));
        settled(&runtime);
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM caption_removed", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            rows, 2,
            "later reconfigurations do not repeat startup cleanup"
        );
        runtime.shutdown();
    }
    include!("metadata_reconfiguration_list_tests.rs");
    include!("file_list_reconfiguration_tests.rs");
    include!("file_list_reconfiguration_fix_tests.rs");
    include!("file_list_pause_tests.rs");
    include!("file_list_reconfiguration_extra_tests.rs");
    include!("file_list_settings_change_tests.rs");
    include!("idle_prepare_list_tests.rs");
    include!("file_list_coverage_tests.rs");
}
impl Drop for Runtime {
    fn drop(&mut self) {
        self.shutdown();
    }
}
