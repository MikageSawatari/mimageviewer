//! Opt-in synthetic benchmark. Keep this module usable with the B2b commit.
use crate::{
    file_list_db::{FileListDb, ListFile, put_file},
    file_list_places::{ListTarget, plan_places},
    file_list_supervisor::{
        self, Command, ListPlan, PlaceConfig, PlaceControl, PlaceEvent, PlaceSink, Startup,
    },
    fts_index::{FtsIndex, IndexKind},
    fts_meta::FtsMetaDb,
    fts_writer_dispatcher::FtsWriterDispatcher,
    index_list_compare::{self, CompareScope},
    indexer_progress::ProgressReporter,
    indexer_supervisor::{self, SupervisorStats},
    ingest_worker::{IngestSession, IngestStats},
    io_semaphore::{GlobalIoSemaphore, IoPriority},
    metadata_ownership::{OwnedRange, root_key},
    search_walker::{FsWalkerIo, WalkerIo},
    search_watcher::{ChangeKind, DebouncedChange},
};
use std::{
    cell::Cell,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::{Duration, Instant},
};
use uuid::Uuid;

const MARKER: &str = "file-list-benchmark-v1.txt";
const DELETE_LIST: &str = "delete-list.db";
const DELETE_META: &str = "delete-meta.db";
const STARTUP_LIST: &str = "startup-list.db";
const FINGERPRINT: &str = "fictional-benchmark-v1";
const ID: Uuid = Uuid::from_u128(1268);

struct Config {
    data: PathBuf,
    rows: usize,
    startup_rows: usize,
    folders: usize,
    limit: Duration,
}
impl Config {
    fn source(&self) -> PathBuf {
        self.data.join("fictional-source")
    }
    fn folder(&self) -> PathBuf {
        self.source().join("fictional-folder")
    }
    fn marker(&self) -> String {
        format!(
            "{}\n{}\n{}\n{}\n",
            root_key(&self.data),
            self.rows,
            self.startup_rows,
            self.folders
        )
    }
    fn path(&self, n: usize) -> PathBuf {
        self.folder().join(format!("fictional-photo-{n:08}.png"))
    }
}

fn number(name: &str, default: usize) -> usize {
    let n = std::env::var(name).map_or(default, |s| s.parse().unwrap());
    assert!(n > 0, "{name} must be positive");
    n
}

fn require_type(path: &Path, directory: bool) {
    let meta = fs::symlink_metadata(path).unwrap();
    assert!(
        !meta.file_type().is_symlink(),
        "link in benchmark fixture: {path:?}"
    );
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        assert_eq!(meta.file_attributes() & 0x400, 0, "reparse point: {path:?}");
    }
    assert!(
        if directory {
            meta.is_dir()
        } else {
            meta.is_file()
        },
        "unexpected fixture entry: {path:?}"
    );
}

fn empty(path: &Path) {
    require_type(path, true);
    assert!(
        fs::read_dir(path).unwrap().next().is_none(),
        "expected empty directory: {path:?}"
    );
}

fn validate(config: &Config) {
    require_type(&config.data, true);
    for item in fs::read_dir(&config.data).unwrap() {
        let path = item.unwrap().path();
        if path == config.source() {
            require_type(&path, true);
            let entries = fs::read_dir(&path)
                .unwrap()
                .collect::<io::Result<Vec<_>>>()
                .unwrap();
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].path(), config.folder());
            empty(&config.folder());
        } else {
            require_type(&path, false);
            let name = path.file_name().unwrap().to_str().unwrap();
            let databases = [DELETE_LIST, DELETE_META, STARTUP_LIST];
            let sidecar = databases
                .iter()
                .any(|db| name == format!("{db}-wal") || name == format!("{db}-shm"));
            assert!(
                name == MARKER || databases.contains(&name) || sidecar,
                "unexpected fixture file: {path:?}"
            );
            if name.ends_with("-wal") {
                assert_eq!(
                    fs::metadata(&path).unwrap().len(),
                    0,
                    "fixture must be checkpointed before copying"
                );
            }
        }
    }
    empty(&config.folder());
    for name in [MARKER, DELETE_LIST, DELETE_META, STARTUP_LIST] {
        require_type(&config.data.join(name), false);
    }
    assert_eq!(
        fs::read_to_string(config.data.join(MARKER)).unwrap(),
        config.marker()
    );
}

fn fixture_row(path: &Path, n: usize) -> ListFile {
    let seconds = 1_800_000_000 + n as i64;
    ListFile {
        path: root_key(path),
        real_path: Some(path.to_string_lossy().into_owned()),
        kind: IndexKind::Image,
        sig_mtime: seconds,
        sig_size: 32_768 + n as i64,
        body_mtime_ms: Some(seconds * 1000 + 17),
        body_size: Some(32_768 + n as i64),
    }
}

fn checkpoint(path: &Path) {
    let c = rusqlite::Connection::open(path).unwrap();
    c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
        r.get::<_, i64>(0)
    })
    .map(|busy| assert_eq!(busy, 0))
    .unwrap();
}

fn create(config: &Config) {
    empty(&config.data);
    assert!(config.startup_rows >= config.folders);
    fs::create_dir_all(config.folder()).unwrap();
    let list = FileListDb::open_at(&config.data.join(DELETE_LIST)).unwrap();
    let meta = FtsMetaDb::open_at(&config.data.join(DELETE_META)).unwrap();
    list.write(|tx| {
        for n in 0..config.rows {
            put_file(tx, &fixture_row(&config.path(n), n))?;
        }
        Ok(())
    })
    .unwrap();
    list.mark_walked(&config.source(), FINGERPRINT).unwrap();
    for n in 0..config.rows {
        let row = fixture_row(&config.path(n), n);
        meta.upsert_meta_ok(
            &row.path,
            ID,
            &config.source(),
            row.kind,
            row.sig_mtime,
            row.sig_size,
        )
        .unwrap();
    }
    drop(list);
    drop(meta);
    let startup = FileListDb::open_at(&config.data.join(STARTUP_LIST)).unwrap();
    // Real spellings and millisecond mtime; only synthetic path keys are made.
    for folder in 0..config.folders {
        let parent = config
            .data
            .join("fictional-startup")
            .join(format!("Folder-{folder:05}"));
        startup
            .write(|tx| {
                for n in (folder..config.startup_rows).step_by(config.folders) {
                    let padding = "x".repeat(n % 41);
                    let path = parent.join(format!("Fictional-{n:06}{padding}.png"));
                    put_file(tx, &fixture_row(&path, n))?;
                }
                Ok(())
            })
            .unwrap();
    }
    drop(startup);
    for file in [DELETE_LIST, DELETE_META, STARTUP_LIST] {
        checkpoint(&config.data.join(file));
    }
    fs::write(config.data.join(MARKER), config.marker()).unwrap();
    validate(config);
    println!(
        "created deletion_rows={} startup_rows={} startup_folders={}",
        config.rows, config.startup_rows, config.folders
    );
}

struct EventSink(crossbeam_channel::Sender<PlaceEvent>);
impl PlaceSink for EventSink {
    fn event(&mut self, event: PlaceEvent) {
        self.0.send(event).unwrap();
    }
}

struct PlaceRunner {
    control: PlaceControl,
    notifications: crossbeam_channel::Sender<DebouncedChange>,
    events: crossbeam_channel::Receiver<PlaceEvent>,
}
impl PlaceRunner {
    fn new(db: &Path, root: &Path) -> Self {
        let places = plan_places(
            &[ListTarget {
                favorite_id: ID,
                path: root.to_owned(),
                wants_list: true,
                wants_similar_watch: true,
            }],
            &[],
            |_| false,
        );
        let config = PlaceConfig {
            watch: places.watches[0].clone(),
            lists: vec![ListPlan {
                place: places.list[0].clone(),
                roots: places.walks,
                fingerprint: FINGERPRINT.into(),
            }],
            common_excluded: vec![],
            startup: Startup::SkipMatching,
            review_after_initial: false,
        };
        let (notifications, rx) = crossbeam_channel::unbounded();
        let (tx, events) = crossbeam_channel::unbounded();
        let control = file_list_supervisor::spawn_with_notifications(
            db.to_owned(),
            config,
            EventSink(tx),
            Arc::new(GlobalIoSemaphore::new(1)),
            || false,
            rx,
        )
        .unwrap();
        assert!(matches!(
            events.recv_timeout(Duration::from_secs(60)).unwrap(),
            PlaceEvent::WatchReady
        ));
        control.commands.send(Command::Start(vec![])).unwrap();
        assert!(matches!(
            events.recv_timeout(Duration::from_secs(60)).unwrap(),
            PlaceEvent::Initial {
                walk: false,
                available: true,
                ..
            }
        ));
        Self {
            control,
            notifications,
            events,
        }
    }
    fn remove(&self, path: PathBuf) -> (PlaceEvent, Duration) {
        let start = Instant::now();
        self.notifications
            .send(DebouncedChange {
                added_or_renamed: false,
                favorite_id: ID,
                path: path.clone(),
                kind: ChangeKind::Remove,
            })
            .unwrap();
        let event = self.events.recv_timeout(Duration::from_secs(60)).unwrap();
        let elapsed = start.elapsed();
        assert!(
            matches!(&event,PlaceEvent::Change {path:p,..}|PlaceEvent::FolderChange {path:p,..} if p==&path),
            "{event:?}"
        );
        (event, elapsed)
    }
    fn finish(self) {
        assert!(
            self.control
                .join_until(Instant::now() + Duration::from_secs(60))
        );
    }
}

#[derive(Default)]
struct CountExists(Cell<usize>);
impl WalkerIo for CountExists {
    type Entries = fs::ReadDir;
    fn try_exists(&self, path: &Path) -> io::Result<bool> {
        self.0.set(self.0.get() + 1);
        path.try_exists()
    }
    fn read_dir(&self, path: &Path) -> io::Result<Self::Entries> {
        FsWalkerIo.read_dir(path)
    }
    fn file_type(&self, e: &fs::DirEntry) -> io::Result<fs::FileType> {
        FsWalkerIo.file_type(e)
    }
    fn metadata(&self, e: &fs::DirEntry) -> io::Result<fs::Metadata> {
        FsWalkerIo.metadata(e)
    }
}

fn scope(path: &Path) -> OwnedRange {
    OwnedRange {
        root: root_key(path),
        exclusions: vec![],
    }
}

struct IndexRun<'a> {
    session: IngestSession<'a>,
    writer: Arc<FtsWriterDispatcher>,
    io: GlobalIoSemaphore,
    stats: Mutex<SupervisorStats>,
    progress: ProgressReporter,
    cancel: AtomicBool,
}
struct IndexTiming {
    elapsed: Duration,
    apply: Duration,
    compare: Duration,
    exists_calls: usize,
    deleted: usize,
}
impl<'a> IndexRun<'a> {
    fn new(meta: &'a FtsMetaDb, fts: &'a Arc<FtsIndex>, data: &Path, root: &Path) -> Self {
        Self {
            session: IngestSession::new_with_derived_text_paths(
                ID,
                root.to_owned(),
                meta,
                fts,
                crate::derived_text::DerivedTextPaths::at(data),
            ),
            writer: FtsWriterDispatcher::start(fts.writer().unwrap(), fts.clone()),
            io: GlobalIoSemaphore::new(1),
            stats: Mutex::new(SupervisorStats::default()),
            progress: ProgressReporter::new(),
            cancel: AtomicBool::new(false),
        }
    }
    fn event(&self, list: &FileListDb, event: PlaceEvent, count_only: bool) -> IndexTiming {
        let start = Instant::now();
        let (path, kind, range) = match event {
            PlaceEvent::FolderChange {
                path, kind, range, ..
            } => (path, kind, Some(range)),
            PlaceEvent::Change { path, kind, .. } => {
                let range = (self
                    .session
                    .meta_db
                    .has_descendants(&root_key(&path))
                    .unwrap()
                    && !fs::metadata(&path).is_ok_and(|m| m.is_dir()))
                .then(|| scope(&path));
                (path, kind, range)
            }
            _ => panic!("expected a change event"),
        };
        let apply_start = Instant::now();
        if count_only {
            self.session
                .meta_db
                .delete_paths(&[root_key(&path)])
                .unwrap();
        } else {
            indexer_supervisor::apply_single_change(
                &self.session,
                &self.writer,
                &self.io,
                &[],
                &self.cancel,
                &self.stats,
                &self.progress,
                path,
                kind,
            );
        }
        let apply = apply_start.elapsed();
        let compare_start = Instant::now();
        let mut calls = 0;
        let mut deleted = 0;
        if let Some(range) = range {
            let owned = scope(&self.session.favorite_root);
            let io = CountExists::default();
            let result = index_list_compare::compare(
                list,
                self.session.meta_db,
                CompareScope {
                    owned: &owned,
                    changed: &range,
                    favorite_id: ID,
                    favorite_root: &self.session.favorite_root,
                    list_place: &self.session.favorite_root,
                    gate: None,
                    captions: None,
                    keep_existing_books: true,
                    observed_books: None,
                    cancel: &self.cancel,
                },
                &io,
                |c, d| {
                    assert!(c.is_empty());
                    if count_only {
                        Ok(IngestStats {
                            deleted: d.len(),
                            ..Default::default()
                        })
                    } else {
                        self.session
                            .apply(
                                c,
                                d,
                                &self.writer,
                                &self.io,
                                IoPriority::Low,
                                &self.cancel,
                                Some(&self.progress),
                            )
                            .map_err(|e| e.to_string())
                    }
                },
            )
            .unwrap();
            assert!(!result.apply_failed && !result.cancelled);
            deleted = result.deleted;
            calls = io.0.get();
        }
        IndexTiming {
            elapsed: start.elapsed(),
            apply,
            compare: compare_start.elapsed(),
            exists_calls: calls,
            deleted,
        }
    }
}

fn distribution(mut values: Vec<Duration>) -> (Duration, Duration) {
    values.sort_unstable();
    let middle = values.len() / 2;
    let median = if values.len() % 2 == 0 {
        values[middle - 1] + (values[middle] - values[middle - 1]) / 2
    } else {
        values[middle]
    };
    (median, *values.last().unwrap())
}

fn copied(config: &Config) -> tempfile::TempDir {
    let tmp = tempfile::tempdir_in(&config.data).unwrap();
    for name in [DELETE_LIST, DELETE_META] {
        fs::copy(config.data.join(name), tmp.path().join(name)).unwrap();
    }
    tmp
}

fn individual(config: &Config, samples: usize, label: &str, count_only: bool) {
    let tmp = copied(config);
    let place = PlaceRunner::new(&tmp.path().join(DELETE_LIST), &config.source());
    let list = FileListDb::open_at(&tmp.path().join(DELETE_LIST)).unwrap();
    let meta = FtsMetaDb::open_at(&tmp.path().join(DELETE_META)).unwrap();
    let fts = Arc::new(FtsIndex::open_at(&tmp.path().join("tantivy")).unwrap());
    let index = IndexRun::new(&meta, &fts, tmp.path(), &config.source());
    let started = Instant::now();
    let mut place_times = Vec::new();
    let mut index_times = Vec::new();
    let mut apply_times = Vec::new();
    let mut compare_times = Vec::new();
    for n in 0..samples {
        if started.elapsed() >= config.limit && label == "all" {
            break;
        }
        let path = config.path(n);
        let key = root_key(&path);
        let (event, elapsed) = place.remove(path);
        place_times.push(elapsed);
        let timing = index.event(&list, event, count_only);
        index_times.push(timing.elapsed);
        apply_times.push(timing.apply);
        compare_times.push(timing.compare);
        assert!(!list.contains_file(&key).unwrap());
        assert!(meta.get(&key).unwrap().is_none());
    }
    let total = started.elapsed();
    let done = place_times.len();
    println!("{label} count_only={count_only} rows={done}/{samples} elapsed={total:?}");
    for (part, values) in [
        ("place", place_times),
        ("index", index_times),
        ("index_apply", apply_times),
        ("index_compare", compare_times),
    ] {
        if !values.is_empty() {
            let sum: Duration = values.iter().sum();
            let (median, max) = distribution(values);
            println!(
                "{label} {part} count_only={count_only} rows={done} elapsed={sum:?} median={median:?} max={max:?}"
            );
        }
    }
    place.finish();
}

// Only the validated, generated empty directory is removed. Restore it even
// if a measurement assertion fails so another execution uses the same fixture.
struct RestoreEmpty(PathBuf);
impl Drop for RestoreEmpty {
    fn drop(&mut self) {
        if let Err(error) = fs::create_dir(&self.0) {
            eprintln!("could not restore benchmark folder {:?}: {error}", self.0);
        }
    }
}

fn folder(config: &Config, count_only: bool) {
    let tmp = copied(config);
    let place = PlaceRunner::new(&tmp.path().join(DELETE_LIST), &config.source());
    let list = FileListDb::open_at(&tmp.path().join(DELETE_LIST)).unwrap();
    let meta = FtsMetaDb::open_at(&tmp.path().join(DELETE_META)).unwrap();
    let fts = Arc::new(FtsIndex::open_at(&tmp.path().join("tantivy")).unwrap());
    let index = IndexRun::new(&meta, &fts, tmp.path(), &config.source());
    empty(&config.folder());
    fs::remove_dir(config.folder()).unwrap();
    let restore = RestoreEmpty(config.folder());
    let (event, place_elapsed) = place.remove(config.folder());
    let timing = index.event(&list, event, count_only);
    assert_eq!(timing.deleted, config.rows);
    println!(
        "folder place count_only={count_only} rows={} elapsed={place_elapsed:?}",
        config.rows
    );
    println!(
        "folder index count_only={count_only} rows={} elapsed={:?} compare_exists_calls={}",
        timing.deleted, timing.elapsed, timing.exists_calls
    );
    println!(
        "folder index_apply count_only={count_only} elapsed={:?}",
        timing.apply
    );
    println!(
        "folder index_compare count_only={count_only} rows={} elapsed={:?}",
        timing.deleted, timing.compare
    );
    place.finish();
    if count_only {
        // The injected place worker uses its normal FsWalkerIo. Independently
        // count the same place application on a fresh copy with a counting IO.
        let counted = copied(config);
        let list = FileListDb::open_at(&counted.path().join(DELETE_LIST)).unwrap();
        let io = CountExists::default();
        let started = Instant::now();
        let result = crate::file_list_scan::apply_change(
            &list,
            &config.source(),
            &config.folder(),
            false,
            &[],
            &io,
            &mut crate::path_key::ExistingPathCasingCache::default(),
        )
        .unwrap();
        let elapsed = started.elapsed();
        assert!(matches!(
            result,
            crate::file_list_scan::ChangeResult::Removed(_)
        ));
        println!(
            "folder place_core rows={} elapsed={elapsed:?} exists_calls={}",
            config.rows,
            io.0.get()
        );
    }
    drop(restore);
}

fn startup(config: &Config, mode: &str) {
    let path = config.data.join(STARTUP_LIST);
    for run in 1..=2 {
        let elapsed = match mode {
            "startup-open" => {
                let start = Instant::now();
                let db = FileListDb::open_at(&path).unwrap();
                let elapsed = start.elapsed();
                drop(db);
                elapsed
            }
            "startup-quick" => {
                let db = rusqlite::Connection::open_with_flags(
                    &path,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                )
                .unwrap();
                let start = Instant::now();
                let result: String = db
                    .query_row("PRAGMA quick_check", [], |r| r.get(0))
                    .unwrap();
                let elapsed = start.elapsed();
                assert_eq!(result, "ok");
                elapsed
            }
            "startup-recover" => {
                let start = Instant::now();
                let db = FileListDb::open_recovering(&path, |msg| panic!("fixture invalid: {msg}"))
                    .unwrap();
                let elapsed = start.elapsed();
                drop(db);
                elapsed
            }
            _ => unreachable!(),
        };
        println!(
            "{mode} pass={run} rows={} folders={} elapsed={elapsed:?}",
            config.startup_rows, config.folders
        );
    }
}

#[test]
#[ignore = "explicit synthetic disk benchmark; create and measure in separate processes"]
fn file_list_deletion_and_startup_benchmark() {
    let input = PathBuf::from(
        std::env::var_os("MIV_FILE_LIST_BENCH_DIR").expect("explicit fixture directory required"),
    );
    let mode = std::env::var("MIV_FILE_LIST_BENCH_MODE").expect("explicit benchmark mode required");
    let config = Config {
        data: std::path::absolute(input).unwrap(),
        rows: number("MIV_FILE_LIST_BENCH_ROWS", 20_000),
        startup_rows: number("MIV_FILE_LIST_BENCH_STARTUP_ROWS", 820_000),
        folders: number("MIV_FILE_LIST_BENCH_FOLDERS", 8_000),
        limit: Duration::from_secs(number("MIV_FILE_LIST_BENCH_SECONDS", 600) as u64),
    };
    if mode == "create" {
        create(&config);
        return;
    }
    validate(&config);
    match mode.as_str() {
        "deletes" => {
            individual(&config, config.rows.min(50), "single", false);
            individual(&config, config.rows.min(50), "single", true);
            individual(&config, config.rows, "all", false);
            individual(&config, config.rows, "all", true);
            folder(&config, false);
            folder(&config, true);
        }
        "startup-open" | "startup-quick" | "startup-recover" => startup(&config, &mode),
        _ => {
            panic!("mode must be create, deletes, startup-open, startup-quick, or startup-recover")
        }
    }
}
