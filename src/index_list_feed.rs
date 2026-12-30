//! One inbox per item index. Filesystem watching belongs to the place owner.
use crate::{
    file_list_db::FileListDb,
    file_list_supervisor::{Command, WalkOutcome},
    indexer_progress::ProgressReporter,
    indexer_supervisor::{self as supervisor, FullScanOutcome, SupervisorParams, SupervisorStats},
    ingest_worker::IngestSession,
    metadata_ownership::{OwnedRange, contains, root_key},
    search_watcher::ChangeKind,
};
use crossbeam_channel::Receiver;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Attached {
        place: PathBuf,
    },
    Change {
        path: PathBuf,
        kind: ChangeKind,
    },
    FolderChange {
        path: PathBuf,
        kind: ChangeKind,
        range: OwnedRange,
    },
    Initial {
        range: OwnedRange,
        walk: bool,
        available: bool,
    },
    CompareRange(OwnedRange),
    WalkStarted(OwnedRange),
    RangeFinished {
        range: OwnedRange,
        finish: Option<OwnerFinish>,
    },
    WalkProgress {
        path: PathBuf,
        total_scanned: usize,
    },
    Overflow,
    Stop,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct OwnerFinish {
    pub outcome: WalkOutcome,
    pub total_scanned: usize,
    pub diag: crate::search_walker::ScanDiag,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CompareReason {
    InitialSkipped,
    FolderChanged,
    Partial,
    OriginFinished(WalkOutcome),
}
impl CompareReason {
    fn lifecycle(self, full: bool) -> bool {
        full && matches!(self, Self::InitialSkipped)
    }
    fn initial_io(self, full: bool) -> bool {
        self.lifecycle(full) || matches!(self, Self::OriginFinished(_))
    }
    fn walked(self) -> Option<WalkOutcome> {
        match self {
            Self::OriginFinished(o) => Some(o),
            _ => None,
        }
    }
    fn cancelled(self) -> bool {
        self.walked() == Some(WalkOutcome::Cancelled)
    }
}
fn covers(range: &OwnedRange, own: &OwnedRange) -> bool {
    contains(&range.root, &own.root)
        && !range
            .exclusions
            .iter()
            .any(|e| own.contains(e) || contains(e, &own.root))
}
#[cfg(test)]
thread_local! {static COMPARISON_COUNT:std::cell::Cell<usize>=const {std::cell::Cell::new(0)};}
struct ListConnection {
    path: PathBuf,
    db: Option<FileListDb>,
    #[cfg(test)]
    opens: usize,
}
impl ListConnection {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            db: None,
            #[cfg(test)]
            opens: 0,
        }
    }
    fn get(&mut self) -> rusqlite::Result<&FileListDb> {
        if self.db.is_none() {
            #[cfg(test)]
            {
                self.opens += 1;
            }
            self.db = Some(FileListDb::open_at(&self.path)?);
        }
        Ok(self.db.as_ref().expect("opened inventory"))
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run(
    params: SupervisorParams,
    meta: Arc<crate::fts_meta::FtsMetaDb>,
    fts: Arc<crate::fts_index::FtsIndex>,
    writer: Arc<crate::fts_writer_dispatcher::FtsWriterDispatcher>,
    io: Arc<crate::io_semaphore::GlobalIoSemaphore>,
    gate: Arc<crate::activity_gate::ActivityGate>,
    list_path: PathBuf,
    request: Arc<dyn Fn(Command) + Send + Sync>,
    cancel: Arc<AtomicBool>,
    stats: Arc<Mutex<SupervisorStats>>,
    progress: ProgressReporter,
    events: Receiver<Event>,
) {
    let mut session = IngestSession::new_with_derived_text_paths(
        params.favorite_id,
        params.favorite_root.clone(),
        &meta,
        &fts,
        params.derived_text_paths.clone(),
    )
    .with_activity_gate(&gate);
    run_session(
        &params,
        &mut session,
        &writer,
        &io,
        list_path,
        &request,
        &cancel,
        &stats,
        &progress,
        events,
    );
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_session(
    params: &SupervisorParams,
    session: &mut IngestSession<'_>,
    writer: &crate::fts_writer_dispatcher::FtsWriterDispatcher,
    io: &crate::io_semaphore::GlobalIoSemaphore,
    list_path: PathBuf,
    request: &Arc<dyn Fn(Command) + Send + Sync>,
    cancel: &AtomicBool,
    stats: &Mutex<SupervisorStats>,
    progress: &ProgressReporter,
    events: Receiver<Event>,
) {
    let own = OwnedRange {
        root: root_key(&params.favorite_root),
        exclusions: params.excluded_roots.iter().map(|p| root_key(p)).collect(),
    };
    let mut seen = params.derived_text_epoch.load(Ordering::Acquire);
    let mut started = Instant::now();
    let mut list = ListConnection::new(list_path);
    // Start drains accepted watcher notices before emitting Initial. Protect the
    // rollback marker before those first single-file writes, too.
    if !prepare(session, params, &own, writer) {
        finish_initial(stats, params, FullScanOutcome::Failed, started);
        progress.clear();
        return;
    }
    let mut walk_result = FullScanOutcome::Complete;
    let mut books_scanned = 0;
    loop {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        let current = params.derived_text_epoch.load(Ordering::Acquire);
        if current != seen && stats.lock().unwrap().initial_scan_done {
            seen = current;
            supervisor::reflect_derived_text(
                session,
                &writer,
                &io,
                &params.excluded_roots,
                &cancel,
                &stats,
                &progress,
            );
        }
        crossbeam_channel::select_biased! {
            recv(events)->event=>{
                let Ok(event)=event else {break;};
                match event {
                    Event::Stop=>break,
                    Event::Attached {place}=>{session.list_place=place;},
                    Event::Overflow=>{stats.lock().unwrap().overflowed=true;},
                    Event::Change {path,kind}=>{
                        let descendants=session.meta_db.has_descendants(&root_key(&path)).unwrap_or_else(|e|{writer.report_failure("index descendants",&e);false});
                        let compare_descendants=descendants && !std::fs::metadata(&path).is_ok_and(|m|m.is_dir());
                        supervisor::apply_single_change(&session,&writer,&io,&params.excluded_roots,&cancel,&stats,&progress,path.clone(),kind);
                        supervisor::mark_activity(&stats);progress.clear();
                        if compare_descendants {let range=OwnedRange {root:root_key(&path),exclusions:vec![]};
                            compare(&mut list,session,&params,&own,&range,CompareReason::FolderChanged,&writer,&io,&cancel,&stats,&progress,&request);}
                    },
                    Event::FolderChange {path,kind,range}=>{
                        supervisor::apply_single_change(&session,&writer,&io,&params.excluded_roots,&cancel,&stats,&progress,path,kind);
                        supervisor::mark_activity(&stats);progress.clear();
                        compare(&mut list,session,&params,&own,&range,CompareReason::FolderChanged,&writer,&io,&cancel,&stats,&progress,&request);
                    },
                    Event::Initial {range,walk,available}=>{
                        started=Instant::now();
                        let prepared=prepare(&session,&params,&own,&writer);
                        if !available || !prepared {finish_initial(&stats,&params,FullScanOutcome::Failed,started);}
                        else if walk {walk_result=FullScanOutcome::Complete;books_scanned=0;stats.lock().unwrap().in_full_scan=true;}
                        else {
                            stats.lock().unwrap().initial_scan_skipped=true;
                            let (outcome,_)=compare(&mut list,session,&params,&own,&range,CompareReason::InitialSkipped,&writer,&io,&cancel,&stats,&progress,&request);
                            supervisor::reflect_derived_text(session,&writer,&io,&params.excluded_roots,&cancel,&stats,&progress);
                            let outcome=if cancel.load(Ordering::Relaxed) {FullScanOutcome::Stopped}else{outcome};
                            let outcome=if outcome==FullScanOutcome::Complete && !mark_complete(&session,&params,&own,&writer) {FullScanOutcome::Failed}else{outcome};
                            finish_initial(&stats,&params,outcome,started);
                        }
                    },
                    Event::CompareRange(range)=>{
                        let quiet = ProgressReporter::new();
                        compare(&mut list,session,params,&own,&range,CompareReason::Partial,writer,io,cancel,stats,&quiet,request);
                    },
                    Event::WalkStarted(range)=>{
                        let beginning=!stats.lock().unwrap().in_full_scan;
                        if beginning {started=Instant::now();walk_result=FullScanOutcome::Complete;books_scanned=0;}
                        if covers(&range,&own) && !prepare(session,params,&own,writer) {walk_result=FullScanOutcome::Failed;}
                        stats.lock().unwrap().in_full_scan=true;
                    },
                    Event::WalkProgress {path,total_scanned}=>{progress.set(format!("走査 ({total_scanned}) {}",path.display()));},
                    Event::RangeFinished {range,finish}=>{
                        let (outcome,books)=compare(&mut list,session,&params,&own,&range,CompareReason::OriginFinished(finish.map_or(WalkOutcome::Complete,|f|f.outcome)),&writer,&io,&cancel,&stats,&progress,&request);
                        books_scanned+=books;walk_result=combine(walk_result,outcome);
                        if let Some(finish)=finish {
                            supervisor::reflect_derived_text(session,&writer,&io,&params.excluded_roots,&cancel,&stats,&progress);
                            if cancel.load(Ordering::Relaxed) {walk_result=FullScanOutcome::Stopped;}
                            if walk_result==FullScanOutcome::Complete && finish.outcome==WalkOutcome::Complete && !mark_complete(&session,&params,&own,&writer) {walk_result=FullScanOutcome::Failed;}
                            let mut s=stats.lock().unwrap();s.last_scan_total_scanned=finish.total_scanned+books_scanned;s.last_scan_diag=finish.diag;drop(s);
                            finish_initial(&stats,&params,walk_result,started);
                        }
                    },
                }
            },
            default(Duration::from_millis(250))=>{}
        }
    }
    stats.lock().unwrap().in_full_scan = false;
    if !stats.lock().unwrap().initial_scan_done {
        finish_initial(&stats, &params, FullScanOutcome::Stopped, started);
    }
    progress.clear();
}

struct ClearProgress<'a>(&'a ProgressReporter);
impl Drop for ClearProgress<'_> {
    fn drop(&mut self) {
        self.0.clear();
    }
}
fn combine(a: FullScanOutcome, b: FullScanOutcome) -> FullScanOutcome {
    match (a, b) {
        (FullScanOutcome::Stopped, _) | (_, FullScanOutcome::Stopped) => FullScanOutcome::Stopped,
        (FullScanOutcome::Failed, _) | (_, FullScanOutcome::Failed) => FullScanOutcome::Failed,
        (FullScanOutcome::Incomplete, _) | (_, FullScanOutcome::Incomplete) => {
            FullScanOutcome::Incomplete
        }
        _ => FullScanOutcome::Complete,
    }
}
fn fingerprint(params: &SupervisorParams) -> String {
    supervisor::fts_scan_fingerprint(
        &params.favorite_root,
        params.favorite_id,
        &params.excluded_roots,
        &supervisor::fts_scan_extensions(),
    )
}
fn prepare(
    session: &IngestSession<'_>,
    params: &SupervisorParams,
    own: &OwnedRange,
    writer: &crate::fts_writer_dispatcher::FtsWriterDispatcher,
) -> bool {
    session
        .meta_db
        .prepare_full_scan(&own.root, &fingerprint(params))
        .map_err(|e| writer.report_failure("index scan preparation", &e))
        .is_ok()
}
fn mark_complete(
    session: &IngestSession<'_>,
    params: &SupervisorParams,
    own: &OwnedRange,
    writer: &crate::fts_writer_dispatcher::FtsWriterDispatcher,
) -> bool {
    session
        .meta_db
        .mark_scanned_once(&own.root, &fingerprint(params))
        .map_err(|e| writer.report_failure("index scan mark", &e))
        .is_ok()
}

#[allow(clippy::too_many_arguments)]
fn compare(
    cache: &mut ListConnection,
    session: &mut IngestSession<'_>,
    params: &SupervisorParams,
    own: &OwnedRange,
    range: &OwnedRange,
    reason: CompareReason,
    writer: &crate::fts_writer_dispatcher::FtsWriterDispatcher,
    io: &crate::io_semaphore::GlobalIoSemaphore,
    cancel: &AtomicBool,
    stats: &Mutex<SupervisorStats>,
    progress: &ProgressReporter,
    request: &Arc<dyn Fn(Command) + Send + Sync>,
) -> (FullScanOutcome, usize) {
    let _clear = ClearProgress(progress);
    #[cfg(test)]
    COMPARISON_COUNT.with(|n| n.set(n.get() + 1));
    #[cfg(test)]
    supervisor::test_before_compare();
    session.reopen_derived_text_connections();
    let mut books_scanned = 0;
    let compared =
        crate::index_list_compare::intersection(own, range).unwrap_or_else(|| own.clone());
    let full = covers(range, own);
    let walked = reason.walked();
    let skipped_initial = reason == CompareReason::InitialSkipped;
    let mut work = || -> Result<_, crate::index_list_compare::CompareError> {
        if reason.cancelled() || cancel.load(Ordering::Relaxed) {
            return Ok(crate::index_list_compare::CompareResult {
                cancelled: true,
                ..Default::default()
            });
        }
        let list = cache
            .get()
            .map_err(crate::index_list_compare::CompareError::Inventory)?;
        let mut books = if walked.is_some() || skipped_initial || reason == CompareReason::Partial {
            crate::index_book_candidates::collect(
                list,
                session.meta_db,
                crate::index_book_candidates::BookScope {
                    owned: &compared,
                    place: &session.list_place,
                    favorite_root: &session.favorite_root,
                    favorite_id: session.favorite_id,
                    captions: session.caption_db(),
                    gate: session.activity_gate,
                    missing_only: skipped_initial,
                    cancel,
                },
                io,
                &crate::search_walker::FsWalkerIo,
            )?
        } else {
            crate::index_book_candidates::BookCandidates::default()
        };
        books_scanned = books.scanned;
        let total = std::cell::Cell::new(0);
        let done = std::cell::Cell::new(0);
        let mut apply = |c, d| {
            let applied = session.apply(
                c,
                d,
                writer,
                io,
                crate::io_semaphore::IoPriority::Low,
                cancel,
                Some(&progress.with_offset(done.get() as u64, total.get() as u64)),
            )?;
            done.set(done.get() + applied.ingested_ok + applied.ingested_failed);
            progress.set_count(done.get() as u64, total.get() as u64);
            supervisor::update_stats(stats, &applied);
            supervisor::mark_activity(stats);
            if reason.initial_io(full) && !stats.lock().unwrap().initial_scan_done {
                let mut s = stats.lock().unwrap();
                s.initial_metadata_bytes_read += applied.metadata_bytes_read;
                s.initial_metadata_files_read += applied.metadata_files_read;
            }
            Ok::<_, tantivy::TantivyError>(applied)
        };
        let mut result = crate::index_list_compare::compare_with_total(
            list,
            session.meta_db,
            crate::index_list_compare::CompareScope {
                owned: own,
                changed: range,
                favorite_id: params.favorite_id,
                favorite_root: &params.favorite_root,
                list_place: &session.list_place,
                gate: session.activity_gate,
                captions: session.caption_db(),
                keep_existing_books: skipped_initial || session.caption_reader_failed(),
                observed_books: Some(&books.eligible),
                cancel,
            },
            &crate::search_walker::FsWalkerIo,
            |n| total.set(n + books.changed.len()),
            &mut apply,
        )?;
        let mut candidates = std::mem::take(&mut books.changed).into_iter();
        loop {
            if result.apply_failed || result.cancelled || cancel.load(Ordering::Relaxed) {
                break;
            }
            let batch = candidates.by_ref().take(500).collect::<Vec<_>>();
            if batch.is_empty() {
                break;
            }
            let applied = apply(batch, vec![])
                .map_err(crate::index_list_compare::CompareError::ApplyAlreadyReported)?;
            result.failed += applied.ingested_failed + applied.derived_text_read_errors;
            result.cancelled |= applied.cancelled;
        }
        for path in &result.recheck_paths {
            request(Command::Recheck(path.clone()));
        }
        Ok(result)
    };
    let outcome = match work() {
        Err(e) => {
            if let crate::index_list_compare::CompareError::Inventory(error) = &e {
                crate::file_list_db::mark_for_rebuild(&cache.path, error);
                writer.report_file_list_failure();
            }
            e.report(writer);
            crate::logger::log(format!("index comparison: {e}"));
            FullScanOutcome::Failed
        }
        Ok(result) => {
            if result.cancelled || cancel.load(Ordering::Relaxed) {
                FullScanOutcome::Stopped
            } else if result.apply_failed || result.failed > 0 {
                FullScanOutcome::Failed
            } else if walked == Some(WalkOutcome::Incomplete) {
                FullScanOutcome::Incomplete
            } else {
                FullScanOutcome::Complete
            }
        }
    };
    #[cfg(test)]
    supervisor::test_after_compare_apply();
    let outcome = if cancel.load(Ordering::Relaxed) {
        FullScanOutcome::Stopped
    } else {
        outcome
    };
    supervisor::mark_activity(stats);
    (outcome, books_scanned)
}

fn finish_initial(
    stats: &Mutex<SupervisorStats>,
    params: &SupervisorParams,
    outcome: FullScanOutcome,
    started: Instant,
) {
    let mut s = stats.lock().unwrap();
    let initial = !s.initial_scan_done;
    s.in_full_scan = false;
    if !(initial && s.initial_scan_skipped && outcome == FullScanOutcome::Complete) {
        s.last_full_outcome = Some(outcome);
        s.last_scan_duration_ms = Some(started.elapsed().as_millis() as u64);
    }
    if initial {
        s.initial_scan_done = true;
        s.initial_scan_duration_ms = s.last_scan_duration_ms;
        crate::perf::event(
            "index",
            "initial_scan_done",
            None,
            0,
            &[
                ("index_kind", "fts".into()),
                ("favorite_id", params.favorite_id.to_string().into()),
                ("skipped", s.initial_scan_skipped.into()),
                (
                    "duration_ms",
                    s.initial_scan_duration_ms.unwrap_or_default().into(),
                ),
                ("metadata_bytes_read", s.initial_metadata_bytes_read.into()),
                ("metadata_files_read", s.initial_metadata_files_read.into()),
            ],
        );
    }
}

pub(crate) fn matches_metadata(
    m: crate::fts_meta::FileMeta,
    c: &crate::search_walker::CandidateFile,
    id: uuid::Uuid,
    root: &str,
) -> bool {
    let row = crate::fts_meta::RangeFileStamp {
        path: m.path,
        favorite_id: m.favorite_id.to_string(),
        favorite_root: m.favorite_root.to_string_lossy().into_owned(),
        kind: m.kind,
        mtime: m.mtime,
        file_size: m.file_size,
        status: m.status as i64,
    };
    crate::index_list_compare::stamp_matches(
        &row,
        c.kind.index_kind(),
        c.diff_mtime,
        c.diff_size,
        id,
        root,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn params(root: &std::path::Path) -> SupervisorParams {
        SupervisorParams {
            derived_text_epoch: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            derived_text_paths: crate::derived_text::DerivedTextPaths::at(root),
            favorite_id: uuid::Uuid::nil(),
            favorite_root: root.to_path_buf(),
            excluded_roots: vec![],
            enable_metadata_index: true,
            skip_initial_scan: false,
            similar_notifier: None,
        }
    }

    #[test]
    fn failed_full_then_folder_or_partial_comparison_keeps_full_statistics_and_marker() {
        let t = tempfile::tempdir().unwrap();
        let meta = crate::fts_meta::FtsMetaDb::open_at(&t.path().join("meta.db")).unwrap();
        let fts = Arc::new(crate::fts_index::FtsIndex::open_at(&t.path().join("fts")).unwrap());
        let writer = crate::fts_writer_dispatcher::FtsWriterDispatcher::start(
            fts.writer().unwrap(),
            fts.clone(),
        );
        let params = params(t.path());
        let mut session = IngestSession::new_with_caption_db_path(
            params.favorite_id,
            t.path().to_path_buf(),
            &meta,
            &fts,
            t.path().join("captions.db"),
        );
        let own = OwnedRange {
            root: root_key(t.path()),
            exclusions: vec![],
        };
        let mut cache = ListConnection::new(t.path().join("list.db"));
        let request: Arc<dyn Fn(Command) + Send + Sync> = Arc::new(|_| {});
        for reason in [
            CompareReason::FolderChanged,
            CompareReason::OriginFinished(WalkOutcome::Complete),
        ] {
            for marker in [None, Some("prior-complete")] {
                meta.clear_scanned_once_for_root(&own.root).unwrap();
                if let Some(m) = marker {
                    meta.mark_scanned_once(&own.root, m).unwrap();
                }
                let stats = Mutex::new(SupervisorStats {
                    initial_scan_done: true,
                    initial_scan_skipped: true,
                    last_full_outcome: Some(FullScanOutcome::Failed),
                    last_scan_duration_ms: Some(99),
                    last_scan_total_scanned: 456,
                    last_scan_diag: crate::search_walker::ScanDiag {
                        read_dir_errors: 7,
                        ..Default::default()
                    },
                    in_full_scan: true,
                    ..Default::default()
                });
                let range = if reason == CompareReason::FolderChanged {
                    own.clone()
                } else {
                    OwnedRange {
                        root: root_key(&t.path().join("partial")),
                        exclusions: vec![],
                    }
                };
                compare(
                    &mut cache,
                    &mut session,
                    &params,
                    &own,
                    &range,
                    reason,
                    &writer,
                    &crate::io_semaphore::GlobalIoSemaphore::new(1),
                    &AtomicBool::new(false),
                    &stats,
                    &ProgressReporter::new(),
                    &request,
                );
                assert_eq!(meta.scanned_once(&own.root).unwrap().as_deref(), marker);
                let s = stats.lock().unwrap();
                assert_eq!(s.last_full_outcome, Some(FullScanOutcome::Failed));
                assert_eq!(s.last_scan_duration_ms, Some(99));
                assert_eq!(s.last_scan_total_scanned, 456);
                assert_eq!(s.last_scan_diag.read_dir_errors, 7);
                assert!(s.in_full_scan);
            }
        }
        assert_eq!(cache.opens, 1);
    }

    #[test]
    fn incomplete_origin_ingests_before_the_final_place_completion_without_changing_marks() {
        let t = tempfile::tempdir().unwrap();
        let inner = t.path().join("inner");
        std::fs::create_dir(&inner).unwrap();
        let path = inner.join("photo.png");
        image::RgbImage::new(1, 1).save(&path).unwrap();
        let stores = crate::metadata_reconfiguration::tests::stores(t.path());
        let params = params(&inner);
        let own = OwnedRange {
            root: root_key(&inner),
            exclusions: vec![],
        };
        let db = FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
        let mut scan = crate::file_list_scan::ScanSession::begin(
            &db,
            t.path(),
            vec![crate::file_list_places::WalkRoot {
                place: root_key(t.path()),
                path: inner.clone(),
                range: own.clone(),
            }],
            vec![],
        )
        .unwrap();
        scan.step(
            &crate::search_walker::FsWalkerIo,
            &stores.io,
            &AtomicBool::new(false),
        )
        .unwrap();
        stores
            .meta
            .mark_scanned_once(&own.root, "previous")
            .unwrap();
        let mut session = IngestSession::new_with_derived_text_paths(
            params.favorite_id,
            inner,
            &stores.meta,
            &stores.fts,
            stores.derived_text_paths.clone(),
        );
        session.list_place = t.path().to_path_buf();
        let stats = Mutex::new(SupervisorStats {
            in_full_scan: true,
            last_full_outcome: Some(FullScanOutcome::Failed),
            last_scan_total_scanned: 42,
            ..Default::default()
        });
        let mut cache = ListConnection::new(t.path().join("file_list.db"));
        let request: Arc<dyn Fn(Command) + Send + Sync> = Arc::new(|_| {});
        compare(
            &mut cache,
            &mut session,
            &params,
            &own,
            &own,
            CompareReason::OriginFinished(WalkOutcome::Incomplete),
            &stores.writer,
            &stores.io,
            &AtomicBool::new(false),
            &stats,
            &ProgressReporter::new(),
            &request,
        );
        assert_eq!(
            stores
                .meta
                .get(&crate::search_index_db::normalize_path(&path))
                .unwrap()
                .unwrap()
                .status,
            crate::fts_meta::FileStatus::Ok
        );
        assert_eq!(
            stores.meta.scanned_once(&own.root).unwrap().as_deref(),
            Some("previous")
        );
        let s = stats.lock().unwrap();
        assert_eq!(s.ingested_ok, 1);
        assert!(s.in_full_scan);
        assert!(!s.initial_scan_done);
        assert_eq!(s.last_full_outcome, Some(FullScanOutcome::Failed));
        assert_eq!(s.last_scan_total_scanned, 42);
    }

    #[test]
    fn a_failed_first_origin_is_not_hidden_by_the_last_successful_comparison() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("photos");
        std::fs::create_dir(&root).unwrap();
        let stores = crate::metadata_reconfiguration::tests::stores(t.path());
        let p = params(&root);
        let own = OwnedRange {
            root: root_key(&root),
            exclusions: vec![],
        };
        let parent = t.path().join("later");
        let list_path = parent.join("list.db");
        let stats = Arc::new(Mutex::new(SupervisorStats::default()));
        let worker_stats = stats.clone();
        let (tx, rx) = crossbeam_channel::unbounded();
        let (ready, entered) = std::sync::mpsc::channel();
        let (release, wait) = std::sync::mpsc::channel();
        tx.send(Event::Initial {
            range: own.clone(),
            walk: true,
            available: true,
        })
        .unwrap();
        tx.send(Event::RangeFinished {
            range: own.clone(),
            finish: None,
        })
        .unwrap();
        tx.send(Event::RangeFinished {
            range: own,
            finish: Some(OwnerFinish {
                outcome: WalkOutcome::Complete,
                total_scanned: 0,
                diag: Default::default(),
            }),
        })
        .unwrap();
        tx.send(Event::Stop).unwrap();
        let worker = std::thread::spawn(move || {
            supervisor::set_after_compare_hook_for_test(ready, wait);
            let mut session = IngestSession::new_with_derived_text_paths(
                p.favorite_id,
                p.favorite_root.clone(),
                &stores.meta,
                &stores.fts,
                stores.derived_text_paths.clone(),
            );
            let request: Arc<dyn Fn(Command) + Send + Sync> = Arc::new(|_| {});
            run_session(
                &p,
                &mut session,
                &stores.writer,
                &stores.io,
                list_path,
                &request,
                &AtomicBool::new(false),
                &worker_stats,
                &ProgressReporter::new(),
                rx,
            );
        });
        entered.recv_timeout(Duration::from_secs(10)).unwrap();
        std::fs::create_dir(&parent).unwrap();
        FileListDb::open_at(&parent.join("list.db")).unwrap();
        release.send(()).unwrap();
        worker.join().unwrap();
        let s = stats.lock().unwrap();
        assert!(s.initial_scan_done);
        assert_eq!(s.last_full_outcome, Some(FullScanOutcome::Failed));
    }

    #[test]
    fn inventory_connection_is_cached_and_failed_open_is_retried_once_per_comparison() {
        let t = tempfile::tempdir().unwrap();
        let parent = t.path().join("not-created");
        let mut cache = ListConnection::new(parent.join("list.db"));
        assert!(cache.get().is_err());
        assert_eq!(cache.opens, 1);
        std::fs::create_dir(&parent).unwrap();
        assert!(cache.get().is_ok());
        assert_eq!(cache.opens, 2);
        for _ in 0..5 {
            assert!(cache.get().is_ok());
        }
        assert_eq!(cache.opens, 2);
    }

    fn run_fixture_events(
        stores: &crate::metadata_reconfiguration::Stores,
        p: &SupervisorParams,
        events: Vec<Event>,
        stats: &Mutex<SupervisorStats>,
    ) {
        let mut session = IngestSession::new_with_derived_text_paths(
            p.favorite_id,
            p.favorite_root.clone(),
            &stores.meta,
            &stores.fts,
            stores.derived_text_paths.clone(),
        );
        let (tx, rx) = crossbeam_channel::unbounded();
        for event in events {
            tx.send(event).unwrap();
        }
        tx.send(Event::Stop).unwrap();
        let request: Arc<dyn Fn(Command) + Send + Sync> = Arc::new(|_| {});
        run_session(
            p,
            &mut session,
            &stores.writer,
            &stores.io,
            p.derived_text_paths
                .path(crate::derived_text::DerivedTextKind::Caption)
                .parent()
                .unwrap()
                .join("file_list.db"),
            &request,
            &AtomicBool::new(false),
            stats,
            &ProgressReporter::new(),
            rx,
        );
    }
    #[test]
    fn cancelled_product_feed_preserves_same_fingerprint_but_invalidates_changed_fingerprint() {
        for same in [false, true] {
            let t = tempfile::tempdir().unwrap();
            let stores = crate::metadata_reconfiguration::tests::stores(t.path());
            let p = params(t.path());
            let own = OwnedRange {
                root: root_key(t.path()),
                exclusions: vec![],
            };
            let expected = fingerprint(&p);
            stores
                .meta
                .mark_scanned_once(&own.root, if same { &expected } else { "old-config" })
                .unwrap();
            let stats = Mutex::new(SupervisorStats::default());
            run_fixture_events(
                &stores,
                &p,
                vec![
                    Event::Initial {
                        range: own.clone(),
                        walk: true,
                        available: true,
                    },
                    Event::RangeFinished {
                        range: own.clone(),
                        finish: Some(OwnerFinish {
                            outcome: WalkOutcome::Cancelled,
                            total_scanned: 0,
                            diag: Default::default(),
                        }),
                    },
                ],
                &stats,
            );
            assert_eq!(
                stores.meta.scanned_once(&own.root).unwrap(),
                if same { Some(expected) } else { None }
            );
            assert_eq!(
                stats.lock().unwrap().last_full_outcome,
                Some(FullScanOutcome::Stopped)
            );
        }
    }
    #[test]
    fn prefix_probe_finds_index_only_books_without_matching_the_prefix_file() {
        let t = tempfile::tempdir().unwrap();
        let stores = crate::metadata_reconfiguration::tests::stores(t.path());
        let key = root_key(&t.path().join("folder.txt"));
        stores
            .meta
            .upsert_meta_ok(
                &key,
                uuid::Uuid::nil(),
                t.path(),
                crate::fts_index::IndexKind::Image,
                0,
                0,
            )
            .unwrap();
        assert!(!stores.meta.has_descendants(&key).unwrap());
        stores
            .meta
            .upsert_meta_ok(
                &format!("{key}/deep/book.zip"),
                uuid::Uuid::nil(),
                t.path(),
                crate::fts_index::IndexKind::Zip,
                0,
                0,
            )
            .unwrap();
        assert!(stores.meta.has_descendants(&key).unwrap());
        assert!(!stores.meta.has_descendants(&format!("{key}2")).unwrap());
    }

    #[test]
    fn comparison_uses_one_denominator_and_one_ingest_for_images_and_existing_caption_books() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("photos");
        std::fs::create_dir(&root).unwrap();
        let image = root.join("image.png");
        image::RgbImage::new(1, 1).save(&image).unwrap();
        let book = root.join("book");
        std::fs::create_dir(&book).unwrap();
        let stores = crate::metadata_reconfiguration::tests::stores(t.path());
        let p = params(&root);
        let caption_path = stores
            .derived_text_paths
            .path(crate::derived_text::DerivedTextKind::Caption);
        crate::ai_caption_db::CaptionDb::open_at(caption_path).unwrap();
        rusqlite::Connection::open(caption_path).unwrap().execute("INSERT INTO captions(item_key,mtime_ms,size,model_id,prompt_version,lang,caption,visible_text,keywords,cover_ref,status,created_at) VALUES(?1,0,0,'test',1,'ja','caption','','[]','','ok',0)",[crate::search_index_db::normalize_path(&book)]).unwrap();
        stores
            .meta
            .upsert_meta_ok(
                &crate::search_index_db::normalize_path(&book),
                p.favorite_id,
                &root,
                crate::fts_index::IndexKind::Folder,
                0,
                0,
            )
            .unwrap();
        let list_path = t.path().join("file_list.db");
        let list = FileListDb::open_at(&list_path).unwrap();
        let mut scan = crate::file_list_scan::ScanSession::begin(
            &list,
            &root,
            vec![crate::file_list_places::WalkRoot {
                place: root_key(&root),
                path: root.clone(),
                range: OwnedRange {
                    root: root_key(&root),
                    exclusions: vec![],
                },
            }],
            vec![],
        )
        .unwrap();
        while !scan.is_finished() {
            scan.step(
                &crate::search_walker::FsWalkerIo,
                &stores.io,
                &AtomicBool::new(false),
            )
            .unwrap();
        }
        // An existing physical image missing only from the inventory also needs ingestion.
        let index_only = root.join("index-only.png");
        image::RgbImage::new(1, 1).save(&index_only).unwrap();
        stores
            .meta
            .upsert_meta_ok(
                &crate::search_index_db::normalize_path(&index_only),
                p.favorite_id,
                &root,
                crate::fts_index::IndexKind::Image,
                0,
                0,
            )
            .unwrap();
        let mut session = IngestSession::new_with_derived_text_paths(
            p.favorite_id,
            root.clone(),
            &stores.meta,
            &stores.fts,
            stores.derived_text_paths.clone(),
        );
        let progress = ProgressReporter::new();
        let observed = progress.clone();
        let (entered, ready) = std::sync::mpsc::channel();
        let (release, wait) = std::sync::mpsc::channel();
        supervisor::FULL_SCAN_AFTER_APPLY_GATE.with(|g| *g.borrow_mut() = Some((entered, wait)));
        let observer = std::thread::spawn(move || {
            ready.recv_timeout(Duration::from_secs(10)).unwrap();
            let eta = observed.snapshot_eta().unwrap();
            assert_eq!((eta.current, eta.total), (3, 3));
            release.send(()).unwrap();
        });
        let own = OwnedRange {
            root: root_key(&root),
            exclusions: vec![],
        };
        let stats = Mutex::new(SupervisorStats::default());
        let request: Arc<dyn Fn(Command) + Send + Sync> = Arc::new(|_| {});
        let (outcome, books) = compare(
            &mut ListConnection::new(list_path),
            &mut session,
            &p,
            &own,
            &own,
            CompareReason::OriginFinished(WalkOutcome::Complete),
            &stores.writer,
            &stores.io,
            &AtomicBool::new(false),
            &stats,
            &progress,
            &request,
        );
        observer.join().unwrap();
        assert_eq!(outcome, FullScanOutcome::Complete);
        assert_eq!(books, 1);
        assert_eq!(stats.lock().unwrap().ingested_ok, 3);
        assert!(progress.snapshot_eta().is_none());
    }

    #[test]
    fn feed_ingests_an_image_typed_row_that_is_now_a_caption_book_only_once() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("photos");
        let book = root.join("book");
        std::fs::create_dir_all(&book).unwrap();
        let stores = crate::metadata_reconfiguration::tests::stores(t.path());
        let p = params(&root);
        let key = crate::search_index_db::normalize_path(&book);
        let captions = stores
            .derived_text_paths
            .path(crate::derived_text::DerivedTextKind::Caption);
        crate::ai_caption_db::CaptionDb::open_at(captions).unwrap();
        rusqlite::Connection::open(captions).unwrap().execute("INSERT INTO captions(item_key,mtime_ms,size,model_id,prompt_version,lang,caption,visible_text,keywords,cover_ref,status,created_at) VALUES(?1,0,0,'test',1,'ja','caption','','[]','','ok',0)",[&key]).unwrap();
        // The caption was already acknowledged; only the old item kind needs repair.
        rusqlite::Connection::open(captions)
            .unwrap()
            .execute("UPDATE captions SET indexed=1 WHERE item_key=?1", [&key])
            .unwrap();
        stores
            .meta
            .upsert_meta_ok(
                &key,
                p.favorite_id,
                &root,
                crate::fts_index::IndexKind::Image,
                0,
                0,
            )
            .unwrap();
        FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
        let range = OwnedRange {
            root: root_key(&root),
            exclusions: vec![],
        };
        let stats = Mutex::new(SupervisorStats::default());
        run_fixture_events(
            &stores,
            &p,
            vec![
                Event::Initial {
                    range: range.clone(),
                    walk: true,
                    available: true,
                },
                Event::RangeFinished {
                    range,
                    finish: Some(OwnerFinish {
                        outcome: WalkOutcome::Complete,
                        total_scanned: 0,
                        diag: Default::default(),
                    }),
                },
            ],
            &stats,
        );
        assert_eq!(stats.lock().unwrap().ingested_ok, 1);
        assert_eq!(
            stats.lock().unwrap().last_full_outcome,
            Some(FullScanOutcome::Complete)
        );
        assert_eq!(
            stores.meta.get(&key).unwrap().unwrap().kind,
            crate::fts_index::IndexKind::Folder
        );
    }

    #[test]
    fn absent_caption_database_removes_old_books_but_unreadable_database_preserves_them() {
        for unreadable in [false, true] {
            let t = tempfile::tempdir().unwrap();
            let root = t.path().join("photos");
            std::fs::create_dir(&root).unwrap();
            let book = root.join("old.zip");
            std::fs::write(&book, b"zip").unwrap();
            let stores = crate::metadata_reconfiguration::tests::stores(t.path());
            let p = params(&root);
            if unreadable {
                std::fs::create_dir(
                    stores
                        .derived_text_paths
                        .path(crate::derived_text::DerivedTextKind::Caption),
                )
                .unwrap();
            }
            let key = crate::search_index_db::normalize_path(&book);
            stores
                .meta
                .upsert_meta_ok(
                    &key,
                    p.favorite_id,
                    &root,
                    crate::fts_index::IndexKind::Zip,
                    1,
                    1,
                )
                .unwrap();
            let mut session = IngestSession::new_with_derived_text_paths(
                p.favorite_id,
                root.clone(),
                &stores.meta,
                &stores.fts,
                stores.derived_text_paths.clone(),
            );
            let own = OwnedRange {
                root: root_key(&root),
                exclusions: vec![],
            };
            let request: Arc<dyn Fn(Command) + Send + Sync> = Arc::new(|_| {});
            compare(
                &mut ListConnection::new(t.path().join("list.db")),
                &mut session,
                &p,
                &own,
                &own,
                CompareReason::OriginFinished(WalkOutcome::Complete),
                &stores.writer,
                &stores.io,
                &AtomicBool::new(false),
                &Mutex::new(SupervisorStats::default()),
                &ProgressReporter::new(),
                &request,
            );
            assert_eq!(stores.meta.get(&key).unwrap().is_some(), unreadable);
            stores
                .meta
                .upsert_meta_ok(
                    &key,
                    p.favorite_id,
                    &root,
                    crate::fts_index::IndexKind::Zip,
                    1,
                    1,
                )
                .unwrap();
            run_fixture_events(
                &stores,
                &p,
                vec![Event::Change {
                    path: book,
                    kind: ChangeKind::Upsert,
                }],
                &Mutex::new(SupervisorStats {
                    initial_scan_done: true,
                    ..Default::default()
                }),
            );
            assert_eq!(stores.meta.get(&key).unwrap().is_some(), unreadable);
        }
    }

    #[test]
    fn timestamp_only_directory_change_does_not_compare_but_file_replacement_does() {
        for replacement in [false, true] {
            let t = tempfile::tempdir().unwrap();
            let root = t.path().join("photos");
            let folder = root.join("folder.txt");
            std::fs::create_dir_all(&folder).unwrap();
            let stores = crate::metadata_reconfiguration::tests::stores(t.path());
            let p = params(&root);
            let child = crate::search_index_db::normalize_path(&folder.join("old.jpg"));
            stores
                .meta
                .upsert_meta_ok(
                    &child,
                    p.favorite_id,
                    &root,
                    crate::fts_index::IndexKind::Image,
                    1,
                    1,
                )
                .unwrap();
            if replacement {
                std::fs::remove_dir(&folder).unwrap();
                std::fs::write(&folder, b"sidecar").unwrap();
            }
            let stats = Mutex::new(SupervisorStats {
                initial_scan_done: true,
                ..Default::default()
            });
            COMPARISON_COUNT.with(|n| n.set(0));
            run_fixture_events(
                &stores,
                &p,
                vec![Event::Change {
                    path: folder,
                    kind: ChangeKind::Upsert,
                }],
                &stats,
            );
            assert_eq!(COMPARISON_COUNT.with(|n| n.get()), usize::from(replacement));
            assert_eq!(stores.meta.get(&child).unwrap().is_some(), !replacement);
        }
    }

    #[test]
    fn partial_after_completed_full_keeps_all_full_statistics_and_marker_even_after_failure() {
        for failed in [false, true] {
            let t = tempfile::tempdir().unwrap();
            let root = t.path().join("photos");
            let partial = root.join("new");
            std::fs::create_dir_all(&partial).unwrap();
            let image = partial.join("a.png");
            image::RgbImage::new(1, 1).save(&image).unwrap();
            let stores = crate::metadata_reconfiguration::tests::stores(t.path());
            let mut p = params(&root);
            p.derived_text_paths = stores.derived_text_paths.clone();
            let own = OwnedRange {
                root: root_key(&root),
                exclusions: vec![],
            };
            let fingerprint = fingerprint(&p);
            if !failed {
                stores
                    .meta
                    .mark_scanned_once(&own.root, &fingerprint)
                    .unwrap();
            }
            let before = SupervisorStats {
                initial_scan_done: true,
                last_full_outcome: Some(if failed {
                    FullScanOutcome::Failed
                } else {
                    FullScanOutcome::Complete
                }),
                last_scan_total_scanned: 17,
                last_scan_duration_ms: Some(42),
                last_scan_diag: crate::search_walker::ScanDiag {
                    read_dir_errors: 3,
                    ..Default::default()
                },
                ingested_ok: 4,
                ..Default::default()
            };
            let stats = Mutex::new(before.clone());
            let list = FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
            let mut scan = crate::file_list_scan::ScanSession::begin(
                &list,
                &root,
                vec![crate::file_list_places::WalkRoot {
                    place: own.root.clone(),
                    path: partial.clone(),
                    range: OwnedRange {
                        root: root_key(&partial),
                        exclusions: vec![],
                    },
                }],
                vec![],
            )
            .unwrap();
            while !scan.is_finished() {
                scan.step(
                    &crate::search_walker::FsWalkerIo,
                    &stores.io,
                    &AtomicBool::new(false),
                )
                .unwrap();
            }
            run_fixture_events(
                &stores,
                &p,
                vec![Event::CompareRange(OwnedRange {
                    root: root_key(&partial),
                    exclusions: vec![],
                })],
                &stats,
            );
            let after = stats.lock().unwrap();
            assert!(!after.in_full_scan);
            assert_eq!(after.last_full_outcome, before.last_full_outcome);
            assert_eq!(after.last_scan_total_scanned, 17);
            assert_eq!(after.last_scan_duration_ms, Some(42));
            assert_eq!(after.last_scan_diag.read_dir_errors, 3);
            assert_eq!(after.ingested_ok, 5);
            assert_eq!(
                stores.meta.scanned_once(&own.root).unwrap().as_deref(),
                (!failed).then_some(fingerprint.as_str())
            );
            assert!(
                stores
                    .meta
                    .get(&crate::search_index_db::normalize_path(&image))
                    .unwrap()
                    .is_some()
            );
        }
    }

    #[test]
    fn matching_book_stamp_does_not_request_a_second_ingestion() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("book.zip");
        std::fs::write(&path, b"archive").unwrap();
        let c = crate::search_walker::book_candidate_file(
            &path,
            crate::search_walker::BookIndexKind::Archive,
        )
        .unwrap();
        let meta = crate::fts_meta::FtsMetaDb::open_at(&t.path().join("fts.db")).unwrap();
        let id = uuid::Uuid::new_v4();
        meta.upsert_meta_ok(
            &c.key,
            id,
            t.path(),
            c.kind.index_kind(),
            c.diff_mtime,
            c.diff_size,
        )
        .unwrap();
        assert!(matches_metadata(
            meta.get(&c.key).unwrap().unwrap(),
            &c,
            id,
            &root_key(t.path())
        ));
        meta.mark_failed(&c.key).unwrap();
        assert!(!matches_metadata(
            meta.get(&c.key).unwrap().unwrap(),
            &c,
            id,
            &root_key(t.path())
        ));
    }
    include!("index_list_failure_tests.rs");
}
