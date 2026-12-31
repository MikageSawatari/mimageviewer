//! One App-owned reader, one replaceable waiting request, one connection/cache.
use super::*;
use std::sync::{Condvar, Mutex};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SearchIndex {
    #[default]
    None,
    Built,
    Reused,
}

impl SearchIndex {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Built => "built",
            Self::Reused => "reused",
        }
    }
}

#[derive(Default)]
pub(super) struct SearchMetrics {
    pub(super) index: SearchIndex,
    pub(super) build_ms: f64,
    pub(super) match_ms: f64,
    pub(super) classify_ms: f64,
    sidecars_ms: f64,
    prepare_ms: f64,
    page_edits_ms: f64,
}

impl SearchMetrics {
    pub(super) fn start() -> Option<std::time::Instant> {
        crate::perf::is_enabled().then(std::time::Instant::now)
    }

    pub(super) fn elapsed(start: Option<std::time::Instant>) -> f64 {
        start.map_or(0.0, |start| start.elapsed().as_secs_f64() * 1000.0)
    }

    fn ready(&self, worker_start: Option<std::time::Instant>) {
        if !crate::perf::is_enabled() {
            return;
        }
        {
            let fields = crate::perf_fields!(    "index": self.index.as_str(),
    "build_ms": self.build_ms,
    "match_ms": self.match_ms,
    "classify_ms": self.classify_ms,
    "sidecars_ms": self.sidecars_ms,
    "prepare_ms": self.prepare_ms,
    "page_edits_ms": self.page_edits_ms,
    "worker_ms": Self::elapsed(worker_start));
            crate::perf_event!("tag_view", "search_ready", seq = 0, fields)
        };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SearchStage {
    Build,
    Match,
    Classify,
    Sidecars,
    Prepare,
}

struct Request {
    data_dir: PathBuf,
    query: String,
    kind_filter: TagViewKindFilter,
    settings: crate::settings::Settings,
    context: Option<Arc<crate::auto_tags::AutoTagReadContext>>,
    page_edit_availability: crate::app::page_edit_snapshot::PageEditAvailability,
    #[cfg(test)]
    test_epoch_scope: Option<crate::page_edit_write_epoch::TestEpochHandle>,
    cancel: Arc<AtomicBool>,
    reply: mpsc::Sender<Result<PreparedTagViewResult, String>>,
}

#[cfg(test)]
type Probe = Arc<dyn Fn(SearchStage, &dyn Fn() -> bool) + Send + Sync>;

struct Shared {
    waiting: Mutex<Option<Request>>,
    wake: Condvar,
    shutdown: AtomicBool,
    #[cfg(test)]
    probe: Option<Probe>,
    #[cfg(test)]
    reject_submit: AtomicBool,
}

impl Shared {
    fn stopped(&self, stage: SearchStage, cancel: Option<&AtomicBool>) -> bool {
        let check = || {
            self.shutdown.load(Ordering::Relaxed)
                || cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed))
        };
        #[cfg(test)]
        if let Some(probe) = &self.probe {
            probe(stage, &check);
        }
        #[cfg(not(test))]
        let _ = stage;
        check()
    }

    fn shutdown(&self) {
        // Serialize publication with taking/waiting/submitting so a wake cannot
        // be lost and an exited worker can never accept a stranded request.
        let mut waiting = self
            .waiting
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        self.shutdown.store(true, Ordering::Relaxed);
        waiting.take();
        self.wake.notify_all();
    }
}

// Also runs on unwind: current and queued receivers disconnect, future submit fails.
struct WorkerExit(Arc<Shared>);
impl Drop for WorkerExit {
    fn drop(&mut self) {
        self.0.shutdown();
    }
}

pub(crate) struct TagViewSearchService {
    shared: Arc<Shared>,
    worker: Option<std::thread::JoinHandle<()>>,
    #[cfg(test)]
    completion: Option<mpsc::Receiver<()>>,
}

impl TagViewSearchService {
    pub(crate) fn new() -> std::io::Result<Self> {
        Self::start(Shared {
            waiting: Mutex::new(None),
            wake: Condvar::new(),
            shutdown: AtomicBool::new(false),
            #[cfg(test)]
            probe: None,
            #[cfg(test)]
            reject_submit: AtomicBool::new(false),
        })
    }

    fn start(shared: Shared) -> std::io::Result<Self> {
        let shared = Arc::new(shared);
        let worker_shared = Arc::clone(&shared);
        #[cfg(test)]
        let (finished, completion) = mpsc::channel::<()>();
        let worker = std::thread::Builder::new()
            .name("tag-view-search".into())
            .spawn(move || {
                #[cfg(test)]
                let _finished = finished;
                worker_loop(worker_shared);
            })?;
        Ok(Self {
            shared,
            worker: Some(worker),
            #[cfg(test)]
            completion: Some(completion),
        })
    }

    pub(crate) fn submit(
        &self,
        data_dir: PathBuf,
        query: String,
        kind_filter: TagViewKindFilter,
        settings: crate::settings::Settings,
        context: Option<Arc<crate::auto_tags::AutoTagReadContext>>,
        page_edit_availability: crate::app::page_edit_snapshot::PageEditAvailability,
    ) -> Result<TagViewPending, String> {
        let submitted_at = std::time::Instant::now();
        let mut waiting = self
            .shared
            .waiting
            .lock()
            .map_err(|_| "タグ検索 worker の要求枠を使えません".to_string())?;
        if self.shared.shutdown.load(Ordering::Relaxed) {
            return Err("タグ検索 worker が終了しました".into());
        }
        #[cfg(test)]
        if self.shared.reject_submit.load(Ordering::Relaxed) {
            return Err("injected tag view submit failure".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let (reply, rx) = mpsc::channel();
        // Assignment drops the replaced sender here, without waiting for the worker.
        *waiting = Some(Request {
            data_dir,
            query,
            kind_filter,
            settings,
            context,
            page_edit_availability,
            #[cfg(test)]
            test_epoch_scope: crate::page_edit_write_epoch::TestEpochScope::capture(),
            cancel: Arc::clone(&cancel),
            reply,
        });
        self.shared.wake.notify_one();
        Ok(TagViewPending {
            cancel,
            rx,
            submitted_at,
        })
    }

    pub(super) fn shutdown(&self) {
        self.shared.shutdown();
    }

    pub(crate) fn shutdown_requested(&self) -> bool {
        self.shared.shutdown.load(Ordering::Relaxed)
    }

    /// Nonblocking completion check for import's frame-by-frame drain. Unlike
    /// the shutdown flag, thread completion guarantees SQLite has been dropped.
    pub(crate) fn is_finished(&self) -> bool {
        self.worker
            .as_ref()
            .is_none_or(|worker| worker.is_finished())
    }

    /// Test isolation barrier. Return success so the owner can join every reader
    /// before reporting an unexpected worker panic as a test failure.
    #[cfg(test)]
    pub(super) fn join_for_test(&mut self) -> bool {
        if let Some(worker) = self.worker.take() {
            if worker.join().is_err() {
                crate::log!("tag view worker panicked during test teardown");
                return false;
            }
        }
        true
    }

    /// Lets an App test wait for a retired, detached worker before TempDir drop.
    #[cfg(test)]
    pub(crate) fn take_completion_for_test(&mut self) -> mpsc::Receiver<()> {
        self.completion
            .take()
            .expect("one completion observer per worker")
    }

    #[cfg(test)]
    pub(crate) fn reject_submits_for_test(&self) {
        self.shared.reject_submit.store(true, Ordering::Relaxed);
    }

    #[cfg(test)]
    fn with_probe(probe: Probe) -> Self {
        Self::start(Shared {
            waiting: Mutex::new(None),
            wake: Condvar::new(),
            shutdown: AtomicBool::new(false),
            probe: Some(probe),
            reject_submit: AtomicBool::new(false),
        })
        .unwrap()
    }

    #[cfg(test)]
    pub(crate) fn before_prepare_for_test(
        entered: mpsc::Sender<()>,
        release: mpsc::Receiver<()>,
    ) -> Self {
        let first = AtomicBool::new(true);
        let release = Mutex::new(release);
        Self::with_probe(Arc::new(move |stage, _| {
            if stage == SearchStage::Prepare && first.swap(false, Ordering::Relaxed) {
                let _ = entered.send(());
                // A deterministic in-flight reader for App's import drain test.
                // Dropping the test sender releases it even during unwinding.
                let _ = release
                    .lock()
                    .unwrap()
                    .recv_timeout(std::time::Duration::from_secs(10));
            }
        }))
    }

    #[cfg(test)]
    pub(crate) fn panic_for_test() -> Self {
        Self::with_probe(Arc::new(|stage, _| {
            if stage == SearchStage::Prepare {
                panic!("injected tag view worker panic");
            }
        }))
    }
}

impl Drop for TagViewSearchService {
    fn drop(&mut self) {
        self.shutdown();
        // Dropping a JoinHandle detaches; production UI never waits for this reader.
        self.worker.take();
    }
}

fn worker_loop(shared: Arc<Shared>) {
    let _exit = WorkerExit(Arc::clone(&shared));
    let mut connection: Option<(PathBuf, crate::tags_db::TagsDb)> = None;
    let mut cache = crate::auto_tags::AutoTagIndexCache::default();
    loop {
        let request = {
            let mut waiting = shared.waiting.lock().expect("tag view request lock");
            while waiting.is_none() && !shared.shutdown.load(Ordering::Relaxed) {
                waiting = shared.wake.wait(waiting).expect("tag view request wait");
            }
            if shared.shutdown.load(Ordering::Relaxed) {
                break;
            }
            waiting.take().expect("woken tag view request")
        };
        #[cfg(test)]
        let _test_epoch_scope = request
            .test_epoch_scope
            .map(crate::page_edit_write_epoch::TestEpochScope::enter);
        let worker_start = SearchMetrics::start();
        let mut metrics = SearchMetrics::default();
        if request.cancel.load(Ordering::Relaxed) {
            continue;
        }
        let stopped = |stage| shared.stopped(stage, Some(&request.cancel));
        let result = (|| {
            if connection
                .as_ref()
                .is_none_or(|(dir, _)| dir != &request.data_dir)
            {
                // data_version belongs to a connection, never compare across opens.
                connection = None;
                cache.reset();
                if stopped(SearchStage::Match) {
                    return Err("cancelled".into());
                }
                let db = crate::tags_db::TagsDb::open_at(&request.data_dir.join("tags.db"))
                    .map_err(|error| format!("タグDBを開けません: {error}"))?;
                connection = Some((request.data_dir.clone(), db));
            }
            let db = &connection.as_ref().expect("opened tag view DB").1;
            let result = run_tag_view_search_indexed_at_stages(
                db,
                &mut cache,
                &request.query,
                request.kind_filter,
                &request.settings,
                &stopped,
                &|| shared.stopped(SearchStage::Build, None),
                request.context.as_deref(),
                &mut metrics,
            )?;
            finish_result(
                result,
                &request.settings,
                &stopped,
                &mut metrics,
                request.page_edit_availability,
                &request.cancel,
            )
        })();
        if !shared.shutdown.load(Ordering::Relaxed) && !request.cancel.load(Ordering::Relaxed) {
            if result.is_ok() {
                metrics.ready(worker_start);
            }
            let _ = request.reply.send(result);
        }
    }
}

#[cfg(test)]
pub(crate) fn privacy_fixture(root: &Path, path: &Path, query: &str) {
    let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut db = crate::tags_db::TagsDb::open_at(&root.join("tags.db")).unwrap();
    let key = crate::tags_db::item_key_for_path(path);
    db.set_item_tags(&key, query.split_whitespace(), crate::tags_db::source::EDIT)
        .unwrap();
    drop(db);
    let mut service = TagViewSearchService::new().unwrap();
    let result = crate::log_privacy_tests::content_stage("tag_view", || {
        let pending = service
            .submit(
                root.to_owned(),
                query.to_owned(),
                TagViewKindFilter::All,
                Default::default(),
                None,
                Default::default(),
            )
            .unwrap();
        pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(15))
            .unwrap()
            .unwrap()
    });
    service.shutdown();
    assert!(service.join_for_test());
    assert_eq!(result.query, query);
    assert!(
        result
            .rows
            .items
            .iter()
            .any(|item| matches!(item, crate::grid_item::GridItem::Image(image) if crate::tags_db::item_key_for_path(image) == key))
    );
}

fn finish_result(
    mut result: TagViewResult,
    settings: &crate::settings::Settings,
    stopped: &dyn Fn(SearchStage) -> bool,
    metrics: &mut SearchMetrics,
    availability: crate::app::page_edit_snapshot::PageEditAvailability,
    cancel: &AtomicBool,
) -> Result<PreparedTagViewResult, String> {
    let sidecars_start = SearchMetrics::start();
    check_search_stopped(&|| stopped(SearchStage::Sidecars))?;
    let mut media_paths = Vec::new();
    for entry in &result.entries {
        check_search_stopped(&|| stopped(SearchStage::Sidecars))?;
        if matches!(entry.kind, TagViewItemKind::Video | TagViewItemKind::Audio) {
            media_paths.push(entry.path.clone());
        }
    }
    let sidecars = crate::app::folder_scan::discover_aggregate_video_sidecars_while(
        settings,
        &media_paths,
        64,
        || !stopped(SearchStage::Sidecars),
    )
    .ok_or_else(|| "cancelled".to_string())?;
    if sidecars.skipped_parents > 0 {
        crate::log!(
            "tag sidecar discovery capped: scanned={} skipped={}",
            sidecars.scanned_parents,
            sidecars.skipped_parents
        );
    }
    for (parent, error) in &sidecars.scan_errors {
        check_search_stopped(&|| stopped(SearchStage::Sidecars))?;
        crate::log!("tag sidecar discovery failed {}: {error}", parent.display());
    }
    result.video_thumb_overrides = sidecars.by_video_path;
    metrics.sidecars_ms = SearchMetrics::elapsed(sidecars_start);
    let prepare_start = SearchMetrics::start();
    let mut result =
        PreparedTagViewResult::prepare_while(result, settings, &|| stopped(SearchStage::Prepare))?;
    metrics.prepare_ms = SearchMetrics::elapsed(prepare_start);
    check_search_stopped(&|| stopped(SearchStage::Prepare))?;
    let edits_start = SearchMetrics::start();
    result.page_edits =
        match crate::app::page_edit_snapshot::PageEditSnapshot::load_and_project_stable(
            &result.rows.items,
            availability,
            cancel,
        ) {
            Ok(edits) => edits,
            Err(error) => {
                crate::log!("tag page edits preparation failed: {error}");
                None
            }
        };
    metrics.page_edits_ms = SearchMetrics::elapsed(edits_start);
    check_search_stopped(&|| stopped(SearchStage::Prepare))?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ops::Deref;
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

    // Always close the connection before the test's TempDir, including assertions.
    struct TestService(TagViewSearchOwner);
    impl TestService {
        fn new(service: TagViewSearchService) -> Self {
            Self(TagViewSearchOwner::for_test(Ok(service)))
        }

        fn shutdown_and_join(&mut self) {
            self.0.shutdown_all();
        }
    }
    impl Deref for TestService {
        type Target = TagViewSearchService;
        fn deref(&self) -> &Self::Target {
            self.0.service_for_test().unwrap()
        }
    }
    impl Drop for TestService {
        fn drop(&mut self) {
            self.0.shutdown_all();
        }
    }

    fn context() -> Arc<crate::auto_tags::AutoTagReadContext> {
        Arc::new(crate::auto_tags::AutoTagReadContext::new(
            Default::default(),
            Arc::new(crate::tag_dictionary::TagDictionary::bundled(0)),
        ))
    }

    #[test]
    fn tag_search_1034_search_metrics_report_built_then_reused_index() {
        let temp = tempfile::tempdir().unwrap();
        fixture(temp.path(), false);
        let db = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();
        let context = context();
        let mut cache = crate::auto_tags::AutoTagIndexCache::default();
        for (expected_index, expected_label) in [
            (SearchIndex::Built, "built"),
            (SearchIndex::Reused, "reused"),
        ] {
            let mut metrics = SearchMetrics::default();
            let result = run_tag_view_search_indexed_at_stages(
                &db,
                &mut cache,
                "blue_sky",
                TagViewKindFilter::All,
                &Default::default(),
                &|_| false,
                &|| false,
                Some(&context),
                &mut metrics,
            )
            .unwrap();
            assert_eq!(metrics.index, expected_index);
            assert_eq!(metrics.index.as_str(), expected_label);
            assert_eq!(result.entries.len(), 1);
        }
    }

    #[test]
    fn tag_search_1034_search_metrics_report_none_without_context() {
        let temp = tempfile::tempdir().unwrap();
        fixture(temp.path(), false);
        let db = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();
        let context = context();
        let mut cache = crate::auto_tags::AutoTagIndexCache::default();
        let mut metrics = SearchMetrics::default();
        // Even an existing cache and a previous request's metrics must not turn
        // a manual-only search into a reported index reuse.
        for (context, expected_label) in [
            (None, "none"),
            (Some(context.as_ref()), "built"),
            (None, "none"),
        ] {
            let result = run_tag_view_search_indexed_at_stages(
                &db,
                &mut cache,
                "manual",
                TagViewKindFilter::All,
                &Default::default(),
                &|_| false,
                &|| false,
                context,
                &mut metrics,
            )
            .unwrap();
            assert_eq!(metrics.index.as_str(), expected_label);
            assert_eq!(result.entries.len(), 1);
        }
    }

    fn fixture(dir: &Path, many_rows: bool) {
        std::fs::create_dir_all(dir).unwrap();
        let audio = dir.join("song.flac");
        std::fs::write(&audio, b"audio").unwrap();
        std::fs::write(dir.join("song.png"), b"sidecar").unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&dir.join("tags.db")).unwrap();
        let key = crate::tags_db::item_key_for_path(&audio);
        db.set_item_tags(&key, ["manual"], "test").unwrap();
        db.connection()
            .execute(
                "INSERT INTO auto_tag_items (item_key,run_id,model_id,vocab_version,score_floor,
             rating_general,rating_sensitive,rating_questionable,rating_explicit,created_at)
             VALUES (?1,1,'test','test',0.2,1,0,0,0,10)",
                [&key],
            )
            .unwrap();
        crate::auto_tag_store::test_insert_tag(db.connection(), &key, "blue_sky", "general", 0.9)
            .unwrap();
        if many_rows {
            db.connection()
                .execute_batch(
                    "WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<5000)
                 INSERT INTO auto_tag_items (item_key,run_id,model_id,vocab_version,score_floor,
                 rating_general,rating_sensitive,rating_questionable,rating_explicit,created_at)
                 SELECT 'fixture-' || x,1,'test','test',0.2,1,0,0,0,10 FROM n;",
                )
                .unwrap();
            for n in 1..=5000 {
                crate::auto_tag_store::test_insert_tag(
                    db.connection(),
                    &format!("fixture-{n}"),
                    "filler",
                    "general",
                    0.9,
                )
                .unwrap();
            }
        }
    }

    fn submit(service: &TagViewSearchService, dir: &Path, query: &str) -> TagViewPending {
        service
            .submit(
                dir.into(),
                query.into(),
                TagViewKindFilter::All,
                Default::default(),
                Some(context()),
                Default::default(),
            )
            .unwrap()
    }

    fn receive(pending: &TagViewPending) -> PreparedTagViewResult {
        pending
            .rx
            .recv_timeout(Duration::from_secs(15))
            .unwrap()
            .unwrap()
    }

    // A probe blocks at an actual stop check, lets shutdown wake it via its stop
    // callback, and bounds a failed test without leaving a worker using TempDir.
    fn blocking_probe(
        target: SearchStage,
        occurrence: usize,
    ) -> (Probe, mpsc::Receiver<()>, Arc<(Mutex<bool>, Condvar)>) {
        let (entered, rx) = mpsc::channel();
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let worker_gate = Arc::clone(&gate);
        let seen = AtomicUsize::new(0);
        let probe = Arc::new(move |stage: SearchStage, stopped: &dyn Fn() -> bool| {
            if stage != target || seen.fetch_add(1, Ordering::Relaxed) + 1 != occurrence {
                return;
            }
            let _ = entered.send(());
            let (lock, wake) = &*worker_gate;
            let mut released = lock.lock().unwrap();
            while !*released && !stopped() {
                released = wake
                    .wait_timeout(released, Duration::from_millis(5))
                    .unwrap()
                    .0;
            }
        });
        (probe, rx, gate)
    }

    #[test]
    fn tag_search_1022_worker_single_reader_replaces_one_waiting_request() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        fixture(temp.path(), false);
        let (probe, entered, gate) = blocking_probe(SearchStage::Build, 2);
        let mut service = TestService::new(TagViewSearchService::with_probe(probe));
        let active = submit(&service, temp.path(), "b");
        entered.recv_timeout(Duration::from_secs(10)).unwrap();
        active.cancel();
        let replaced = submit(&service, temp.path(), "blue");
        let latest = submit(&service, temp.path(), "blue_sky");
        assert!(matches!(
            replaced.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
        {
            let waiting = service.shared.waiting.lock().unwrap();
            assert_eq!(waiting.as_ref().unwrap().query, "blue_sky");
        }
        // The running request retains the build despite cancellation, while the
        // latest request cannot start on another thread or deliver prematurely.
        assert!(matches!(active.try_recv(), Err(mpsc::TryRecvError::Empty)));
        assert!(matches!(latest.try_recv(), Err(mpsc::TryRecvError::Empty)));
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        let result = receive(&latest);
        assert_eq!(result.query, "blue_sky");
        assert_eq!(result.rows.items.len(), 1);
        assert!(matches!(
            active.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
        service.shutdown_and_join();
        assert!(
            service
                .submit(
                    temp.path().into(),
                    "x".into(),
                    TagViewKindFilter::All,
                    Default::default(),
                    None,
                    Default::default()
                )
                .is_err()
        );
    }

    #[test]
    fn tag_search_1022_worker_shutdown_stops_every_stage_and_closes_db() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        for (stage, occurrence) in [
            (SearchStage::Build, 4), // 4,096-row check, after cache/build entry
            (SearchStage::Match, 4),
            (SearchStage::Classify, 2),
            (SearchStage::Sidecars, 2),
            (SearchStage::Prepare, 2),
        ] {
            let temp = tempfile::tempdir().unwrap();
            fixture(temp.path(), stage == SearchStage::Build);
            let (probe, entered, _) = blocking_probe(stage, occurrence);
            let mut service = TestService::new(TagViewSearchService::with_probe(probe));
            let pending = submit(&service, temp.path(), "blue_sky");
            entered
                .recv_timeout(Duration::from_secs(15))
                .unwrap_or_else(|error| panic!("did not reach {stage:?}: {error}"));
            service.shutdown_and_join();
            assert!(
                matches!(pending.try_recv(), Err(mpsc::TryRecvError::Disconnected)),
                "shutdown must not publish a partial {stage:?} result"
            );
            // Windows refuses this if SQLite still holds the connection open.
            std::fs::rename(temp.path().join("tags.db"), temp.path().join("closed.db")).unwrap();
        }
    }

    #[test]
    fn tag_search_1022_worker_cancel_stops_every_request_stage() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        for stage in [
            SearchStage::Match,
            SearchStage::Classify,
            SearchStage::Sidecars,
            SearchStage::Prepare,
        ] {
            let temp = tempfile::tempdir().unwrap();
            fixture(temp.path(), false);
            let (probe, entered, _) = blocking_probe(stage, 2);
            let service = TestService::new(TagViewSearchService::with_probe(probe));
            let pending = submit(&service, temp.path(), "blue_sky");
            entered.recv_timeout(Duration::from_secs(10)).unwrap();
            pending.cancel();
            assert!(
                matches!(
                    pending.rx.recv_timeout(Duration::from_secs(10)),
                    Err(mpsc::RecvTimeoutError::Disconnected)
                ),
                "{stage:?}"
            );
            // Cancellation retires a request, not its persistent worker.
            assert_eq!(
                receive(&submit(&service, temp.path(), "manual"))
                    .rows
                    .items
                    .len(),
                1
            );
        }
    }

    #[test]
    fn tag_search_1022_worker_reuses_connection_observes_commits_and_reopens_directory() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first");
        let second = temp.path().join("second");
        fixture(&first, false);
        fixture(&second, false);
        let service = TestService::new(TagViewSearchService::new().unwrap());
        assert_eq!(
            receive(&submit(&service, &first, "blue_sky"))
                .rows
                .items
                .len(),
            1
        );
        let writer = crate::tags_db::TagsDb::open_at(&first.join("tags.db")).unwrap();
        crate::auto_tag_store::test_set_tags(
            writer.connection(),
            &crate::tags_db::item_key_for_path(&first.join("song.flac")),
            &[("red_sky", "general", 0.9)],
        )
        .unwrap();
        assert!(
            receive(&submit(&service, &first, "blue_sky"))
                .rows
                .items
                .is_empty()
        );
        assert_eq!(
            receive(&submit(&service, &first, "red_sky"))
                .rows
                .items
                .len(),
            1
        );
        // Both connections can have equal data_version; directory switches reset
        // the cache unconditionally, including switching back to the earlier dir.
        assert_eq!(
            receive(&submit(&service, &second, "blue_sky"))
                .rows
                .items
                .len(),
            1
        );
        assert!(
            receive(&submit(&service, &second, "red_sky"))
                .rows
                .items
                .is_empty()
        );
        assert_eq!(
            receive(&submit(&service, &first, "red_sky"))
                .rows
                .items
                .len(),
            1
        );
    }
}
