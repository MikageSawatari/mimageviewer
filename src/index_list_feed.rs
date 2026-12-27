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
    Overflow,
    Full,
    MetadataFull,
    Stop,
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
    loop {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        crossbeam_channel::select_biased! {
            recv(events)->event=>{
                let Ok(event)=event else {break;};
                match event {
                    Event::Stop=>break,
                    Event::Attached {place}=>{session.list_place=place;},
                    Event::Full|Event::MetadataFull=>request(Command::Walk(params.favorite_root.clone())),
                    Event::Overflow=>{stats.lock().unwrap().overflowed=true;},
                    Event::Change {path,kind}=>supervisor::apply_single_change(&session,&writer,&io,&params.excluded_roots,&cancel,&stats,&progress,path,kind),
                    Event::FolderChange {path,kind,range}=>{
                        supervisor::apply_single_change(&session,&writer,&io,&params.excluded_roots,&cancel,&stats,&progress,path,kind);
                        let should_compare={let s=stats.lock().unwrap();s.initial_scan_done || !s.in_full_scan};
                        if should_compare {compare(&list_path,&mut session,&params,&own,&range,None,&writer,&io,&cancel,&stats,&progress,&request,started);}
                    },
                    Event::Initial {range,walk,available}=>{
                        started=Instant::now();
                        if !available {finish_initial(&stats,&params,FullScanOutcome::Failed,started);}
                        else if walk {stats.lock().unwrap().in_full_scan=true;}
                        else {
                            stats.lock().unwrap().initial_scan_skipped=true;
                            compare(&list_path,&mut session,&params,&own,&range,None,&writer,&io,&cancel,&stats,&progress,&request,started);
                            supervisor::reflect_derived_text(&mut session,&writer,&io,&params.excluded_roots,&cancel,&stats,&progress);
                        }
                    },
                    Event::WalkStarted(range)=>{debug_assert!(crate::metadata_ownership::overlaps(&own.root,&range.root));let mut s=stats.lock().unwrap();if !s.in_full_scan {started=Instant::now();}s.in_full_scan=true;},
                    Event::WalkObservation {range,total_scanned,diag}=>{debug_assert!(crate::metadata_ownership::overlaps(&own.root,&range.root));
                        let mut s=stats.lock().unwrap();s.last_scan_total_scanned=total_scanned;s.last_scan_diag=diag;
                    },
                    Event::WalkFinished {range,outcome}=>{
                        if outcome==WalkOutcome::Cancelled {finish_initial(&stats,&params,FullScanOutcome::Stopped,started);}
                        else {compare(&list_path,&mut session,&params,&own,&range,Some(outcome),&writer,&io,&cancel,&stats,&progress,&request,started);supervisor::reflect_derived_text(&mut session,&writer,&io,&params.excluded_roots,&cancel,&stats,&progress);}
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
pub(crate) fn compare(
    list_path: &std::path::Path,
    session: &mut IngestSession<'_>,
    params: &SupervisorParams,
    own: &OwnedRange,
    range: &OwnedRange,
    walked: Option<WalkOutcome>,
    writer: &crate::fts_writer_dispatcher::FtsWriterDispatcher,
    io: &crate::io_semaphore::GlobalIoSemaphore,
    cancel: &AtomicBool,
    stats: &Mutex<SupervisorStats>,
    progress: &ProgressReporter,
    request: &Arc<dyn Fn(Command) + Send + Sync>,
    started: Instant,
) {
    let skipped_initial = {
        let s = stats.lock().unwrap();
        !s.initial_scan_done && s.initial_scan_skipped
    };
    struct KeepWalking<'a> {
        stats: &'a Mutex<SupervisorStats>,
        keep: bool,
    }
    impl Drop for KeepWalking<'_> {
        fn drop(&mut self) {
            if self.keep {
                self.stats.lock().unwrap().in_full_scan = true;
            }
        }
    }
    let _walking = KeepWalking {
        stats,
        keep: walked.is_none() && stats.lock().unwrap().in_full_scan,
    };
    let full = contains(&range.root, &own.root)
        && !range
            .exclusions
            .iter()
            .any(|e| own.contains(e) || contains(e, &own.root));
    let fingerprint = supervisor::fts_scan_fingerprint(
        &params.favorite_root,
        params.favorite_id,
        &params.excluded_roots,
        &supervisor::fts_scan_extensions(),
    );
    let mut work = || -> Result<_, String> {
        let list = FileListDb::open_at(list_path).map_err(|e| e.to_string())?;
        if full {
            session
                .meta_db
                .clear_scanned_once_for_root(&own.root)
                .map_err(|e| e.to_string())?;
        }
        let total = std::cell::Cell::new(0);
        let done = std::cell::Cell::new(0);
        let result = crate::index_list_compare::compare_with_total(
            &list,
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
                if !stats.lock().unwrap().initial_scan_done {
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
                    &crate::index_list_compare::intersection(own, range)
                        .unwrap_or_else(|| own.clone()),
                    list_path,
                    walked.is_none(),
                    writer,
                    io,
                    cancel,
                    stats,
                    progress,
                ) {
                    crate::logger::log(format!("index caption books: {e}"));
                    finish_initial(stats, params, FullScanOutcome::Failed, started);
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
                if full && (walked == Some(WalkOutcome::Complete) || skipped_initial) {
                    if let Err(e) = session.meta_db.mark_scanned_once(&own.root, &fingerprint) {
                        writer.report_failure("index comparison mark", &e);
                        finish_initial(stats, params, FullScanOutcome::Failed, started);
                        return;
                    }
                }
                FullScanOutcome::Complete
            }
        }
    };
    finish_initial(stats, params, outcome, started);
    progress.clear();
}

fn add_books(
    session: &mut IngestSession<'_>,
    own: &OwnedRange,
    list_path: &std::path::Path,
    missing_only: bool,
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
    let list = FileListDb::open_at(list_path).map_err(|e| e.to_string())?;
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
            if !stats.lock().unwrap().initial_scan_done {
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
        if !stats.lock().unwrap().initial_scan_done {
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
