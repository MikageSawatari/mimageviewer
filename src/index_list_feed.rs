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
    WalkStarted(OwnedRange),
    WalkObservation {
        range: OwnedRange,
        total_scanned: usize,
        diag: crate::search_walker::ScanDiag,
    },
    WalkFinished {
        range: OwnedRange,
        outcome: WalkOutcome,
    },
    OriginFinished {
        range: OwnedRange,
        outcome: WalkOutcome,
    },
    Overflow,
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CompareReason {
    InitialSkipped,
    WalkFinished(WalkOutcome),
    FolderChanged,
    OriginFinished(WalkOutcome),
}
impl CompareReason {
    fn lifecycle(self, full: bool) -> bool {
        full && matches!(self, Self::InitialSkipped | Self::WalkFinished(_))
    }
    fn initial_io(self, full: bool) -> bool {
        self.lifecycle(full) || matches!(self, Self::OriginFinished(_))
    }
    fn walked(self) -> Option<WalkOutcome> {
        match self {
            Self::WalkFinished(o) | Self::OriginFinished(o) => Some(o),
            _ => None,
        }
    }
    fn cancelled(self) -> bool {
        self.walked() == Some(WalkOutcome::Cancelled)
    }
    fn mark(self, full: bool) -> bool {
        self.lifecycle(full)
            && (self == Self::InitialSkipped || self.walked() == Some(WalkOutcome::Complete))
    }
}
fn covers(range: &OwnedRange, own: &OwnedRange) -> bool {
    contains(&range.root, &own.root)
        && !range
            .exclusions
            .iter()
            .any(|e| own.contains(e) || contains(e, &own.root))
}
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
    let own = OwnedRange {
        root: root_key(&params.favorite_root),
        exclusions: params.excluded_roots.iter().map(|p| root_key(p)).collect(),
    };
    let mut seen = params.derived_text_epoch.load(Ordering::Acquire);
    let mut started = Instant::now();
    let mut list = ListConnection::new(list_path);
    let mut observation = None;
    loop {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        crossbeam_channel::select_biased! {
            recv(events)->event=>{
                let Ok(event)=event else {break;};
                let origin=matches!(&event,Event::OriginFinished{..});
                match event {
                    Event::Stop=>break,
                    Event::Attached {place}=>{session.list_place=place;},
                    Event::Overflow=>{stats.lock().unwrap().overflowed=true;},
                    Event::Change {path,kind}=>supervisor::apply_single_change(&session,&writer,&io,&params.excluded_roots,&cancel,&stats,&progress,path,kind),
                    Event::FolderChange {path,kind,range}=>{
                        supervisor::apply_single_change(&session,&writer,&io,&params.excluded_roots,&cancel,&stats,&progress,path,kind);
                        let should_compare={let s=stats.lock().unwrap();s.initial_scan_done || !s.in_full_scan};
                        if should_compare {compare(&mut list,&mut session,&params,&own,&range,CompareReason::FolderChanged,&writer,&io,&cancel,&stats,&progress,&request,started,None);}
                    },
                    Event::Initial {range,walk,available}=>{
                        started=Instant::now();
                        if !available {finish_initial(&stats,&params,FullScanOutcome::Failed,started);}
                        else if walk {stats.lock().unwrap().in_full_scan=true;}
                        else {
                            stats.lock().unwrap().initial_scan_skipped=true;
                            compare(&mut list,&mut session,&params,&own,&range,CompareReason::InitialSkipped,&writer,&io,&cancel,&stats,&progress,&request,started,None);
                            supervisor::reflect_derived_text(&mut session,&writer,&io,&params.excluded_roots,&cancel,&stats,&progress);
                        }
                    },
                    Event::WalkStarted(range)=>{debug_assert!(crate::metadata_ownership::overlaps(&own.root,&range.root));let mut s=stats.lock().unwrap();if !s.in_full_scan {started=Instant::now();}s.in_full_scan=true;},
                    Event::WalkObservation {range,total_scanned,diag}=>{debug_assert!(crate::metadata_ownership::overlaps(&own.root,&range.root));
                        if covers(&range,&own) {observation=Some((total_scanned,diag));}
                    },
                    Event::WalkFinished {range,outcome}|Event::OriginFinished {range,outcome}=>{
                        let reason=if origin {CompareReason::OriginFinished(outcome)}else{CompareReason::WalkFinished(outcome)};
                        let diagnostic=if covers(&range,&own) {observation.take()} else {None};
                        compare(&mut list,&mut session,&params,&own,&range,reason,&writer,&io,&cancel,&stats,&progress,&request,started,diagnostic);
                        if !reason.cancelled() {supervisor::reflect_derived_text(&mut session,&writer,&io,&params.excluded_roots,&cancel,&stats,&progress);}
                    },
                }
            },
            default(Duration::from_millis(250))=>{
                let current=params.derived_text_epoch.load(Ordering::Acquire);
                if current!=seen && stats.lock().unwrap().initial_scan_done {
                    seen=current;
                    supervisor::reflect_derived_text(&mut session,&writer,&io,&params.excluded_roots,&cancel,&stats,&progress);
                }
            }
        }
    }
    stats.lock().unwrap().in_full_scan = false;
    if !stats.lock().unwrap().initial_scan_done {
        finish_initial(&stats, &params, FullScanOutcome::Stopped, started);
    }
    progress.clear();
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
    started: Instant,
    observation: Option<(usize, crate::search_walker::ScanDiag)>,
) {
    let Some(compared) = crate::index_list_compare::intersection(own, range) else {
        return;
    };
    let full = covers(range, own);
    let walked = reason.walked();
    let skipped_initial = reason == CompareReason::InitialSkipped;
    let fingerprint = supervisor::fts_scan_fingerprint(
        &params.favorite_root,
        params.favorite_id,
        &params.excluded_roots,
        &supervisor::fts_scan_extensions(),
    );
    let mut work = || -> Result<_, String> {
        if reason.cancelled() || cancel.load(Ordering::Relaxed) {
            return Ok(crate::index_list_compare::CompareResult {
                cancelled: true,
                ..Default::default()
            });
        }
        let list = cache.get().map_err(|e| e.to_string())?;
        if reason.lifecycle(full) {
            session
                .meta_db
                .clear_scanned_once_for_root(&own.root)
                .map_err(|e| e.to_string())?;
        }
        let total = std::cell::Cell::new(0);
        let done = std::cell::Cell::new(0);
        let result = crate::index_list_compare::compare_with_total(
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
                cancel,
            },
            &crate::search_walker::FsWalkerIo,
            |n| total.set(n),
            |c, d| {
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
            },
        )
        .map_err(|e| e.to_string())?;
        for path in &result.recheck_paths {
            request(Command::Recheck(path.clone()));
        }
        Ok(result)
    };
    let outcome = match work() {
        Err(e) => {
            crate::logger::log(format!("index comparison: {e}"));
            FullScanOutcome::Failed
        }
        Ok(result) => {
            if (walked.is_some() || skipped_initial) && !result.cancelled {
                if let Err(e) = add_books(
                    session,
                    &compared,
                    cache
                        .db
                        .as_ref()
                        .expect("successful comparison opened inventory"),
                    skipped_initial,
                    reason.initial_io(full),
                    writer,
                    io,
                    cancel,
                    stats,
                    progress,
                ) {
                    crate::logger::log(format!("index caption books: {e}"));
                    complete_comparison(
                        reason,
                        full,
                        FullScanOutcome::Failed,
                        observation,
                        stats,
                        params,
                        started,
                    );
                    return;
                }
            }
            if result.cancelled || cancel.load(Ordering::Relaxed) {
                FullScanOutcome::Stopped
            } else if result.failed > 0 {
                FullScanOutcome::Failed
            } else if walked == Some(WalkOutcome::Incomplete) {
                FullScanOutcome::Incomplete
            } else {
                if reason.mark(full) {
                    if let Err(e) = session.meta_db.mark_scanned_once(&own.root, &fingerprint) {
                        writer.report_failure("index comparison mark", &e);
                        complete_comparison(
                            reason,
                            full,
                            FullScanOutcome::Failed,
                            observation,
                            stats,
                            params,
                            started,
                        );
                        return;
                    }
                }
                FullScanOutcome::Complete
            }
        }
    };
    supervisor::mark_activity(stats);
    complete_comparison(reason, full, outcome, observation, stats, params, started);
    progress.clear();
}

fn complete_comparison(
    reason: CompareReason,
    full: bool,
    outcome: FullScanOutcome,
    observation: Option<(usize, crate::search_walker::ScanDiag)>,
    stats: &Mutex<SupervisorStats>,
    params: &SupervisorParams,
    started: Instant,
) {
    if reason.lifecycle(full) {
        if let Some((total, diag)) = observation {
            let mut s = stats.lock().unwrap();
            s.last_scan_total_scanned = total;
            s.last_scan_diag = diag;
        }
        finish_initial(stats, params, outcome, started);
    } else if matches!(reason, CompareReason::WalkFinished(_)) {
        stats.lock().unwrap().in_full_scan = false;
    }
}

fn add_books(
    session: &mut IngestSession<'_>,
    own: &OwnedRange,
    list: &FileListDb,
    missing_only: bool,
    lifecycle: bool,
    writer: &crate::fts_writer_dispatcher::FtsWriterDispatcher,
    io: &crate::io_semaphore::GlobalIoSemaphore,
    cancel: &AtomicBool,
    stats: &Mutex<SupervisorStats>,
    progress: &ProgressReporter,
) -> Result<(), String> {
    session.reopen_caption_connection();
    let Some(captions) = session.caption_db() else {
        return Ok(());
    };
    let keys = captions
        .ok_keys_in_ranges(&own.sql_ranges())
        .map_err(|e| e.to_string())?;
    let mut cache = crate::path_key::ExistingPathCasingCache::default();
    let mut batch = Vec::new();
    let mut failed = false;
    for key in keys {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if list.contains_file(&key).map_err(|e| e.to_string())? {
            continue;
        }
        let previous = session.meta_db.get(&key).map_err(|e| e.to_string())?;
        if missing_only && previous.is_some() {
            continue;
        }
        // Only physical books; image captions already participated in the inventory comparison.
        let path = std::path::Path::new(&key);
        if let crate::index_candidate::CandidateObservation::Eligible(c) =
            crate::index_candidate::observe_candidate(
                path,
                key.clone(),
                Some(captions),
                &mut cache,
                &crate::search_walker::FsWalkerIo,
            )
            .map_err(|e| e.to_string())?
        {
            if matches!(c.kind, crate::search_walker::CandidateKind::Book(_)) {
                let same = previous.is_some_and(|m| {
                    matches_metadata(
                        m,
                        &c,
                        session.favorite_id,
                        &root_key(&session.favorite_root),
                    )
                });
                if !same {
                    batch.push(c);
                }
            }
        }
        if batch.len() == 500 {
            let applied = session
                .apply(
                    std::mem::take(&mut batch),
                    vec![],
                    writer,
                    io,
                    crate::io_semaphore::IoPriority::Low,
                    cancel,
                    Some(progress),
                )
                .map_err(|e| e.to_string())?;
            supervisor::update_stats(stats, &applied);
            if lifecycle && !stats.lock().unwrap().initial_scan_done {
                let mut s = stats.lock().unwrap();
                s.initial_metadata_bytes_read += applied.metadata_bytes_read;
                s.initial_metadata_files_read += applied.metadata_files_read;
            }
            if applied.ingested_failed > 0 || applied.derived_text_read_errors > 0 {
                failed = true;
            }
        }
    }
    if !batch.is_empty() {
        let applied = session
            .apply(
                batch,
                vec![],
                writer,
                io,
                crate::io_semaphore::IoPriority::Low,
                cancel,
                Some(progress),
            )
            .map_err(|e| e.to_string())?;
        supervisor::update_stats(stats, &applied);
        if lifecycle && !stats.lock().unwrap().initial_scan_done {
            let mut s = stats.lock().unwrap();
            s.initial_metadata_bytes_read += applied.metadata_bytes_read;
            s.initial_metadata_files_read += applied.metadata_files_read;
        }
        if applied.ingested_failed > 0 || applied.derived_text_read_errors > 0 {
            failed = true;
        }
    }
    if failed {
        Err("book ingestion failed".into())
    } else {
        Ok(())
    }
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
            CompareReason::WalkFinished(WalkOutcome::Complete),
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
                    Instant::now(),
                    Some((1, Default::default())),
                );
                assert_eq!(meta.scanned_once(&own.root).unwrap().as_deref(), marker);
                let s = stats.lock().unwrap();
                assert_eq!(s.last_full_outcome, Some(FullScanOutcome::Failed));
                assert_eq!(s.last_scan_duration_ms, Some(99));
                assert_eq!(s.last_scan_total_scanned, 456);
                assert_eq!(s.last_scan_diag.read_dir_errors, 7);
                assert_eq!(s.in_full_scan, reason == CompareReason::FolderChanged);
            }
        }
        assert_eq!(cache.opens, 1);
    }

    #[test]
    fn intermediate_origin_does_not_end_initial_or_publish_full_statistics() {
        let t = tempfile::tempdir().unwrap();
        let p = params(t.path());
        let stats = Mutex::new(SupervisorStats {
            in_full_scan: true,
            last_full_outcome: Some(FullScanOutcome::Failed),
            last_scan_total_scanned: 42,
            ..Default::default()
        });
        let reason = CompareReason::OriginFinished(WalkOutcome::Complete);
        assert!(!reason.mark(true));
        complete_comparison(
            reason,
            true,
            FullScanOutcome::Complete,
            Some((1, Default::default())),
            &stats,
            &p,
            Instant::now(),
        );
        let s = stats.lock().unwrap();
        assert!(!s.initial_scan_done);
        assert!(s.in_full_scan);
        assert_eq!(s.last_full_outcome, Some(FullScanOutcome::Failed));
        assert_eq!(s.last_scan_total_scanned, 42);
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
            crate::file_list_scan::WalkExtent::Partial,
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
            Instant::now(),
            None,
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
}
