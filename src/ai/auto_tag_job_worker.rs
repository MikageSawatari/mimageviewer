//! A tagging job owns its SQLite connection, metadata and shared runtime lease.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use super::caption_job_worker::CaptionTarget;
use super::job_item_timing::JobItemTiming;
use super::runtime::{AiRuntimeInitOwner, AiRuntimeInitWait};
use super::tagger::{TaggerMetadata, TaggerOutput};
use crate::ai_caption_db::FileSignature;
use crate::app::book_cover::{BookCover, BookCoverEnv, BookCoverFailure, resolve_book_cover};
use crate::rotation_db::{Rotation, RotationDb};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

pub(crate) const MODEL_ID: &str = "haruka-tagger@a65f3de8a32d";
pub(crate) const SCORE_FLOOR: f64 = 0.2;

pub(crate) struct AutoTagWorkerConfig {
    pub model_path: PathBuf,
    pub metadata_path: PathBuf,
    pub tags_db_path: PathBuf,
    pub rotation_db_path: PathBuf,
    pub raw: crate::raw::RawDecodeContext,
    pub book_cover_env: BookCoverEnv,
    pub input_seq: u64,
}

pub(crate) enum AutoTagCommand {
    Item(CaptionTarget),
    Finish,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AutoTagOutcome {
    Created,
    AlreadyCreated,
    Missing,
    Unconverted,
    PasswordRequired,
    VideoCover,
    Failed,
    Discarded,
    Cancelled,
}

impl AutoTagOutcome {
    fn log_word(self) -> &'static str {
        match self {
            Self::Created => "Created",
            Self::AlreadyCreated => "AlreadyCreated",
            Self::Missing => "Missing",
            Self::Unconverted => "Unconverted",
            Self::PasswordRequired => "PasswordRequired",
            Self::VideoCover => "VideoCover",
            Self::Failed => "Failed",
            Self::Discarded => "Discarded",
            Self::Cancelled => "Cancelled",
        }
    }
}

pub(crate) enum AutoTagEvent {
    Changed { item_key: String },
    ItemDone(AutoTagOutcome),
    Finished(Result<(), String>),
}

pub(crate) struct AutoTagWorker {
    pub commands: Sender<AutoTagCommand>,
    pub events: Receiver<AutoTagEvent>,
    cancel: Arc<AtomicBool>,
}

impl Drop for AutoTagWorker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

#[cfg(test)]
impl AutoTagWorker {
    pub(crate) fn test_channels(
        cancel: Arc<AtomicBool>,
    ) -> (Self, Receiver<AutoTagCommand>, Sender<AutoTagEvent>) {
        let (commands, requests) = mpsc::channel();
        let (tx, events) = mpsc::channel();
        (
            Self {
                commands,
                events,
                cancel,
            },
            requests,
            tx,
        )
    }
}

pub(crate) fn spawn(
    config: AutoTagWorkerConfig,
    runtime: Arc<AiRuntimeInitOwner>,
    activity: crate::LocalAiActivityLease,
    cancel: Arc<AtomicBool>,
    repaint: egui::Context,
    hold: Option<crate::idle_prepare::owner::IdleHold>,
) -> std::io::Result<AutoTagWorker> {
    let (commands, requests) = mpsc::channel();
    let (events_tx, events) = mpsc::channel();
    let worker_cancel = cancel.clone();
    let wake = repaint.clone();
    std::thread::Builder::new()
        .name("auto-tag-job".into())
        .spawn(move || {
            // Held even when the App drops its receiver during an ORT call.
            let _activity = activity;
            let result = if hold.as_ref().is_some_and(|hold| {
                !hold.wait_until_quiet(|| worker_cancel.load(Ordering::Acquire))
            }) {
                Ok(())
            } else {
                runtime.start(move || wake.request_repaint());
                let mut config = config;
                if config.book_cover_env.books_root.is_none() {
                    config.book_cover_env.books_root = Some(crate::books::default_books_root());
                }
                run(
                    &config,
                    &runtime,
                    &worker_cancel,
                    requests,
                    &events_tx,
                    &repaint,
                )
            };
            drop(hold);
            if let Err(error) = &result {
                crate::log!("auto_tag_job: {error}");
            }
            send(&events_tx, &repaint, AutoTagEvent::Finished(result));
        })?;
    Ok(AutoTagWorker {
        commands,
        events,
        cancel,
    })
}

fn send(tx: &Sender<AutoTagEvent>, repaint: &egui::Context, event: AutoTagEvent) -> bool {
    let sent = tx.send(event).is_ok();
    repaint.request_repaint();
    sent
}

fn stage(config: &AutoTagWorkerConfig, kind: &str, started: Instant) {
    crate::perf_event!(
        "auto_tag",
        kind,
        seq = config.input_seq,
        {
            "ms": started.elapsed().as_secs_f64() * 1000.0,
        },
    );
}

fn run(
    config: &AutoTagWorkerConfig,
    owner: &AiRuntimeInitOwner,
    cancel: &Arc<AtomicBool>,
    requests: Receiver<AutoTagCommand>,
    events: &Sender<AutoTagEvent>,
    repaint: &egui::Context,
) -> Result<(), String> {
    let _ai_hold = owner.trt_worker_lifecycle().ai_use_tracker().hold();
    let timing = JobItemTiming::new("auto_tag", "auto_tag_job", Instant::now());
    let runtime = match owner.wait_terminal_while(|| !cancel.load(Ordering::Acquire)) {
        AiRuntimeInitWait::Ready(runtime) => runtime,
        AiRuntimeInitWait::Failed(error) => return Err(error.to_string()),
        AiRuntimeInitWait::Cancelled => return Ok(()),
    };
    let started = Instant::now();
    let metadata = TaggerMetadata::load(&config.metadata_path).map_err(|e| e.to_string())?;
    stage(config, "metadata_load", started);
    let mut db =
        crate::tags_db::TagsDb::open_at(&config.tags_db_path).map_err(|e| e.to_string())?;
    db.begin_worker_writes();
    let rotation = match std::fs::metadata(&config.rotation_db_path) {
        Ok(_) => Some(
            RotationDb::open_readonly_at(&config.rotation_db_path).map_err(|e| e.to_string())?,
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.to_string()),
    };
    let run_id = next_run_id(db.connection_mut(), true).map_err(|e| e.to_string())?;
    receive_commands(
        requests,
        cancel,
        events,
        repaint,
        timing,
        |target| {
            process_target(
                config,
                db.connection_mut(),
                rotation.as_ref(),
                cancel,
                target,
                run_id,
                true,
                None,
                &mut |image| {
                    super::tagger::infer(&runtime, &metadata, image, &config.model_path)
                        .map_err(|e| e.to_string())
                },
            )
        },
        || {
            if let Err(error) = runtime.release_external_session(&config.model_path) {
                crate::log!("auto_tag_job: release tagger session: {error}");
            }
        },
    )
}

/// The job boundary is the end of recv, never a temporarily empty queue.
/// All normal, cancellation and error exits release before Finished is sent.
pub(super) fn receive_commands(
    requests: Receiver<AutoTagCommand>,
    cancel: &AtomicBool,
    events: &Sender<AutoTagEvent>,
    repaint: &egui::Context,
    mut timing: JobItemTiming,
    mut process: impl FnMut(&CaptionTarget) -> Result<AutoTagOutcome, String>,
    release: impl FnOnce(),
) -> Result<(), String> {
    let result = (|| {
        while let Ok(command) = requests.recv() {
            let AutoTagCommand::Item(target) = command else {
                break;
            };
            let received_at = timing.received(Instant::now());
            let result = process(&target)?;
            if result == AutoTagOutcome::Created
                && !send(
                    events,
                    repaint,
                    AutoTagEvent::Changed {
                        item_key: crate::tags_db::item_key_for_path(target.path()),
                    },
                )
            {
                break;
            }
            let sent = send(events, repaint, AutoTagEvent::ItemDone(result));
            timing.done(result.log_word(), received_at, Instant::now());
            if !sent {
                break;
            }
            if cancel.load(Ordering::Acquire) {
                break;
            }
        }
        Ok(())
    })();
    timing.finish();
    release();
    result
}

pub(crate) fn next_run_id(conn: &mut Connection, repaint: bool) -> rusqlite::Result<i64> {
    let _write = if repaint {
        crate::auto_tags::AUTO_TAG_WRITES.begin()
    } else {
        crate::auto_tags::AUTO_TAG_WRITES.begin_quiet(None)
    };
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let previous: Option<String> = tx
        .query_row(
            "SELECT value FROM tag_meta WHERE key='auto_tag_run_id'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let next = previous
        .as_deref()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0)
        .checked_add(1)
        .ok_or(rusqlite::Error::InvalidQuery)?;
    tx.execute(
        "INSERT OR REPLACE INTO tag_meta(key,value) VALUES('auto_tag_run_id',?1)",
        [next.to_string()],
    )?;
    tx.commit()?;
    Ok(next)
}

struct SourceStamp {
    item_path: PathBuf,
    signature_path: PathBuf,
    signature: FileSignature,
    cover_ref: String,
    rotation: Rotation,
}

fn signature(path: &Path) -> Option<FileSignature> {
    FileSignature::from_metadata(&std::fs::metadata(path).ok()?)
}

fn already_created(conn: &Connection, source: &SourceStamp) -> rusqlite::Result<bool> {
    created_for_signature(
        conn,
        &source.item_path,
        source.signature.mtime_ms,
        source.signature.size as i64,
        &source.cover_ref,
        source.rotation,
        false,
    )
}

/// Exact body time for observed images; migrated inventory rows compare whole seconds.
pub(crate) fn created_for_signature(
    conn: &Connection,
    path: &Path,
    time: i64,
    size: i64,
    cover_ref: &str,
    rotation: Rotation,
    seconds: bool,
) -> rusqlite::Result<bool> {
    let mut stmt = conn.prepare_cached(
        "SELECT mtime FROM auto_tag_items WHERE item_key=?1 AND size=?2
         AND COALESCE(cover_ref,'')=?3 AND COALESCE(rotation,0)=?4 AND model_id=?5 AND vocab_version=?5"
    )?;
    let recorded: Option<i64> = stmt
        .query_row(
            params![
                crate::tags_db::item_key_for_path(path),
                size,
                cover_ref,
                rotation.degrees(),
                MODEL_ID
            ],
            |row| row.get::<_, Option<i64>>(0),
        )
        .optional()?
        .flatten();
    Ok(recorded.is_some_and(|mtime| {
        if seconds {
            mtime.div_euclid(1000) == time
        } else {
            mtime == time
        }
    }))
}

pub(crate) fn process_target(
    config: &AutoTagWorkerConfig,
    conn: &mut Connection,
    rotation_db: Option<&RotationDb>,
    cancel: &Arc<AtomicBool>,
    target: &CaptionTarget,
    run_id: i64,
    repaint: bool,
    expected: Option<FileSignature>,
    infer: &mut impl FnMut(&image::DynamicImage) -> Result<TaggerOutput, String>,
) -> Result<AutoTagOutcome, String> {
    if cancel.load(Ordering::Acquire) {
        return Ok(AutoTagOutcome::Cancelled);
    }
    let started = Instant::now();
    let cover = match target {
        CaptionTarget::Image(_) => None,
        CaptionTarget::Book { path, kind } => {
            match resolve_book_cover(path, *kind, &config.book_cover_env) {
                BookCover::Readable(cover) => Some(cover),
                BookCover::VideoFrame { .. } => return Ok(AutoTagOutcome::VideoCover),
                BookCover::Unreadable(reason) => {
                    return Ok(match reason {
                        BookCoverFailure::Missing => AutoTagOutcome::Missing,
                        BookCoverFailure::Unconverted => AutoTagOutcome::Unconverted,
                        BookCoverFailure::PasswordRequired => AutoTagOutcome::PasswordRequired,
                        BookCoverFailure::ReadFailed => AutoTagOutcome::Failed,
                    });
                }
            }
        }
    };
    stage(config, "source_resolve", started);
    let location = cover
        .as_ref()
        .map(|c| c.location.clone())
        .unwrap_or_else(|| crate::thumb_loader::ReadLocation::File(target.path().to_owned()));
    let key = crate::edit_source::caption_rotation_key(
        &location,
        config.book_cover_env.books_root.as_deref(),
    );
    let angle = crate::edit_source::read_caption_rotation(rotation_db, key.as_deref())
        .map_err(|e| e.to_string())?;
    let source = if let Some(cover) = &cover {
        SourceStamp {
            item_path: target.path().to_owned(),
            signature_path: cover.signature_path.clone(),
            signature: cover.signature,
            cover_ref: cover.cover_ref.clone(),
            rotation: angle,
        }
    } else {
        let Some(sig) = signature(target.path()) else {
            return Ok(if target.path().exists() {
                AutoTagOutcome::Failed
            } else {
                AutoTagOutcome::Missing
            });
        };
        SourceStamp {
            item_path: target.path().to_owned(),
            signature_path: target.path().to_owned(),
            signature: sig,
            cover_ref: String::new(),
            rotation: angle,
        }
    };
    if expected.is_some_and(|expected| expected != source.signature) {
        return Ok(AutoTagOutcome::Discarded);
    }
    if already_created(conn, &source).map_err(|e| e.to_string())? {
        return Ok(AutoTagOutcome::AlreadyCreated);
    }
    let started = Instant::now();
    let decoded = match &cover {
        Some(cover) => super::image_job_input::decode_cover(cover, angle, &config.raw, cancel),
        None => super::image_job_input::decode_image(target.path(), angle, &config.raw, cancel),
    };
    stage(config, "image_load", started);
    if cancel.load(Ordering::Acquire) {
        return Ok(AutoTagOutcome::Cancelled);
    }
    let image = match decoded {
        Ok(image) => image,
        Err(error) => {
            crate::log!("auto_tag_job: image decode: {error}");
            return Ok(AutoTagOutcome::Failed);
        }
    };
    let started = Instant::now();
    let output = infer(&image)?;
    stage(config, "infer", started);
    let started = Instant::now();
    let saved = save_with_notice(conn, &source, run_id, &output, cancel, repaint)
        .map_err(|e| e.to_string());
    stage(config, "save", started);
    saved
}

#[cfg(test)]
fn save(
    conn: &mut Connection,
    source: &SourceStamp,
    run_id: i64,
    output: &TaggerOutput,
    cancel: &AtomicBool,
) -> rusqlite::Result<AutoTagOutcome> {
    save_with_notice(conn, source, run_id, output, cancel, true)
}

fn save_with_notice(
    conn: &mut Connection,
    source: &SourceStamp,
    run_id: i64,
    output: &TaggerOutput,
    cancel: &AtomicBool,
    repaint: bool,
) -> rusqlite::Result<AutoTagOutcome> {
    if cancel.load(Ordering::Acquire) {
        return Ok(AutoTagOutcome::Cancelled);
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if signature(&source.signature_path) != Some(source.signature) {
        crate::log!("auto_tag_job: discarded changed source");
        return Ok(AutoTagOutcome::Discarded);
    }
    if cancel.load(Ordering::Acquire) {
        return Ok(AutoTagOutcome::Cancelled);
    }
    let key = crate::tags_db::item_key_for_path(&source.item_path);
    let _write = if repaint {
        crate::auto_tags::AUTO_TAG_WRITES.begin_for_key(&key)
    } else {
        crate::auto_tags::AUTO_TAG_WRITES.begin_quiet(Some(&key))
    };
    let tags = output
        .tags
        .iter()
        .filter(|tag| f64::from(tag.score) >= SCORE_FLOOR)
        .map(|tag| crate::auto_tag_store::StoredTag {
            tag: tag.tag.clone(),
            category: crate::tag_dictionary::AutoTagCategory::parse(tag.category.as_str())
                .expect("tagger category is a stored category"),
            score: f64::from(tag.score),
        })
        .collect::<Vec<_>>();
    let terms = crate::auto_tag_store::encode(&tx, "main", &tags)?;
    let created_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    tx.execute(
        "INSERT OR REPLACE INTO auto_tag_items
        (item_key,run_id,model_id,vocab_version,score_floor,mtime,size,cover_ref,rotation,
         rating_general,rating_sensitive,rating_questionable,rating_explicit,created_at,terms)
         VALUES(?1,?2,?3,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
        params![
            key,
            run_id,
            MODEL_ID,
            SCORE_FLOOR,
            source.signature.mtime_ms,
            source.signature.size as i64,
            source.cover_ref,
            source.rotation.degrees(),
            output.ratings[0],
            output.ratings[1],
            output.ratings[2],
            output.ratings[3],
            created_at,
            terms
        ],
    )?;
    if cancel.load(Ordering::Acquire) {
        return Ok(AutoTagOutcome::Cancelled);
    }
    tx.commit()?;
    Ok(AutoTagOutcome::Created)
}

#[cfg(test)]
pub(crate) fn privacy_fixture(root: &Path, path: &Path, marker: &str) {
    let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let config = AutoTagWorkerConfig {
        model_path: root.join("unused.onnx"),
        metadata_path: root.join("unused.json"),
        tags_db_path: root.join("tags.db"),
        rotation_db_path: root.join("rotation.db"),
        raw: crate::raw::RawDecodeContext::new(
            Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap()),
            Default::default(),
        ),
        book_cover_env: BookCoverEnv::default(),
        input_seq: 0,
    };
    let mut db = crate::tags_db::TagsDb::open_at(&config.tags_db_path).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let result = crate::log_privacy_tests::content_stage("auto_tag", || {
        process_target(
            &config,
            db.connection_mut(),
            None,
            &cancel,
            &CaptionTarget::Image(path.to_owned()),
            1,
            false,
            None,
            &mut |_| {
                Ok(TaggerOutput {
                    ratings: [0.1, 0.2, 0.3, 0.4],
                    tags: vec![super::tagger::TaggerTag {
                        tag: marker.to_owned(),
                        category: super::tagger::TaggerCategory::General,
                        score: 0.8,
                    }],
                })
            },
        )
        .unwrap()
    });
    assert_eq!(result, AutoTagOutcome::Created);
    assert_eq!(
        db.connection()
            .query_row("SELECT COUNT(*) FROM auto_tag_items", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    let saved: String = db
        .connection()
        .query_row("SELECT tag FROM auto_tag_terms", [], |row| row.get(0))
        .unwrap();
    assert_eq!(saved, marker);
}

#[cfg(test)]
mod tests {
    use super::super::tagger::{TaggerCategory, TaggerTag};
    use super::*;

    fn source(dir: &Path) -> SourceStamp {
        let path = dir.join("image.png");
        std::fs::write(&path, b"first source").unwrap();
        SourceStamp {
            item_path: path.clone(),
            signature_path: path.clone(),
            signature: signature(&path).unwrap(),
            cover_ref: String::new(),
            rotation: Rotation::default(),
        }
    }

    #[test]
    fn idle_prepare_auto_tag_worker_waits_before_runtime_and_returns_hold() {
        for cancelled in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let (release, exit) = app.start_blocked_idle_prepare_for_test();
            let runtime = AiRuntimeInitOwner::failed_for_test("fictional initialization failure");
            let path = app.tmp.path();
            let config = AutoTagWorkerConfig {
                model_path: path.join("fiction.onnx"),
                metadata_path: path.join("fiction.json"),
                tags_db_path: path.join("unused-tags.db"),
                rotation_db_path: path.join("unused-rotation.db"),
                raw: crate::raw::RawDecodeContext::new(
                    Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap()),
                    Default::default(),
                ),
                book_cover_env: BookCoverEnv {
                    books_root: Some(path.join("fictional-books")),
                    ..Default::default()
                },
                input_seq: 0,
            };
            let cancel = Arc::new(AtomicBool::new(false));
            let worker = spawn(
                config,
                runtime,
                app.local_ai_activity_lease(),
                cancel.clone(),
                egui::Context::default(),
                Some(app.idle_prepare.owner.hold()),
            )
            .unwrap();
            app.idle_prepare.owner.wait_for_hold_waiter_for_test();
            assert!(worker.events.try_recv().is_err());
            assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 1);
            cancel.store(cancelled, Ordering::Release);
            app.idle_prepare.stop();
            release.send(()).unwrap();
            let AutoTagEvent::Finished(result) = worker
                .events
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap()
            else {
                panic!("expected terminal result");
            };
            assert_eq!(result.is_ok(), cancelled);
            assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
            exit.recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
        }
    }

    #[test]
    fn ai_idle_release_auto_tag_early_cancel_and_errors_return_job_use() {
        for terminal in ["init-error", "metadata-error", "cancel"] {
            let temp = tempfile::tempdir().unwrap();
            let owner = if terminal == "metadata-error" {
                AiRuntimeInitOwner::ready_for_test(Arc::new(
                    super::super::runtime::AiRuntime::empty_for_test(),
                ))
            } else {
                AiRuntimeInitOwner::failed_for_test("fake initialization failure")
            };
            let tracker = owner.trt_worker_lifecycle().ai_use_tracker();
            assert!(!tracker.consume_release_for_test());
            let config = AutoTagWorkerConfig {
                model_path: temp.path().join("unused.onnx"),
                metadata_path: temp.path().join("missing.json"),
                tags_db_path: temp.path().join("tags.db"),
                rotation_db_path: temp.path().join("rotation.db"),
                raw: crate::raw::RawDecodeContext::new(
                    Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap()),
                    Default::default(),
                ),
                book_cover_env: BookCoverEnv::default(),
                input_seq: 0,
            };
            let (_commands, requests) = mpsc::channel();
            let (events, _received) = mpsc::channel();
            let result = run(
                &config,
                &owner,
                &Arc::new(AtomicBool::new(terminal == "cancel")),
                requests,
                &events,
                &egui::Context::default(),
            );
            assert_eq!(result.is_ok(), terminal == "cancel");
            assert_eq!(tracker.hold_count_for_test(), 0);
            assert!(!tracker.consume_release_for_test());
        }
    }

    fn output() -> TaggerOutput {
        TaggerOutput {
            ratings: [0.1, 0.2, 0.3, 0.4],
            tags: vec![
                TaggerTag {
                    tag: "long_hair".into(),
                    category: TaggerCategory::General,
                    score: 0.8,
                },
                TaggerTag {
                    tag: "hidden_hair".into(),
                    category: TaggerCategory::General,
                    score: 0.7,
                },
                TaggerTag {
                    tag: "low".into(),
                    category: TaggerCategory::Character,
                    score: 0.1,
                },
            ],
        }
    }

    #[test]
    fn auto_tag_saves_preserve_hand_tag_preparation_stamp_and_manual_writes_invalidate_it() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let dir = tempfile::tempdir().unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&dir.path().join("tags.db")).unwrap();
        let source = source(dir.path());
        let key = crate::tags_db::item_key_for_path(&source.item_path);
        // Existing hand-tag list preparation accepts this publication stamp.
        let hand_preparation = crate::tags_db::TAG_WRITES.sample();
        let run_id = next_run_id(db.connection_mut(), true).unwrap();
        assert_eq!(crate::tags_db::TAG_WRITES.sample(), hand_preparation);
        let automatic_before = crate::auto_tags::AUTO_TAG_WRITES.sample();
        assert_eq!(
            save(
                db.connection_mut(),
                &source,
                run_id,
                &output(),
                &AtomicBool::new(false)
            )
            .unwrap(),
            AutoTagOutcome::Created
        );
        let automatic_after = crate::auto_tags::AUTO_TAG_WRITES.sample();
        assert_eq!(automatic_after.active_writers, 0);
        assert_eq!(
            automatic_after.completed_writes,
            automatic_before.completed_writes + 1
        );
        assert_eq!(
            crate::auto_tags::AUTO_TAG_WRITES.changed_keys_since(
                automatic_before.completed_writes,
                automatic_after.completed_writes
            ),
            Some(vec![key.clone()])
        );
        assert_eq!(crate::tags_db::TAG_WRITES.sample(), hand_preparation);
        assert!(crate::tags_db::TAG_WRITES.accepts(hand_preparation));
        db.set_item_tags(&key, ["manual"], crate::tags_db::source::EDIT)
            .unwrap();
        assert!(!crate::tags_db::TAG_WRITES.accepts(hand_preparation));
        assert_eq!(crate::auto_tags::AUTO_TAG_WRITES.sample(), automatic_after);
    }

    #[test]
    fn auto_tag_save_replaces_only_automatic_output_and_preserves_hidden_and_manual_tags() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let dir = tempfile::tempdir().unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&dir.path().join("tags.db")).unwrap();
        let source = source(dir.path());
        let key = crate::tags_db::item_key_for_path(&source.item_path);
        db.connection()
            .execute(
                "INSERT INTO item_tags VALUES(?1,'manual','manual',1)",
                [&key],
            )
            .unwrap();
        db.connection()
            .execute("INSERT INTO tag_item_state VALUES(?1,1,'edit')", [&key])
            .unwrap();
        db.connection()
            .execute(
                "INSERT INTO auto_tag_hidden VALUES(?1,'hidden_hair',5)",
                [&key],
            )
            .unwrap();
        // Seed a previous inference; terms cannot exist without its record.
        save(
            db.connection_mut(),
            &source,
            1,
            &output(),
            &AtomicBool::new(false),
        )
        .unwrap();
        crate::auto_tag_store::test_set_tags(db.connection(), &key, &[("old", "general", 0.9)])
            .unwrap();
        assert_eq!(
            save(
                db.connection_mut(),
                &source,
                42,
                &output(),
                &AtomicBool::new(false)
            )
            .unwrap(),
            AutoTagOutcome::Created
        );
        let mut tags: Vec<String> = crate::auto_tag_store::test_read_tags(db.connection(), &key)
            .unwrap()
            .into_iter()
            .map(|tag| tag.tag)
            .collect();
        tags.sort();
        assert_eq!(tags, ["hidden_hair", "long_hair"]);
        let read = |table: &str| {
            db.connection()
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| {
                    r.get::<_, i64>(0)
                })
                .unwrap()
        };
        assert_eq!(
            (
                read("item_tags"),
                read("tag_item_state"),
                read("auto_tag_hidden")
            ),
            (1, 1, 1)
        );
        let run: i64 = db
            .connection()
            .query_row("SELECT run_id FROM auto_tag_items", [], |r| r.get(0))
            .unwrap();
        assert_eq!(run, 42);
    }

    #[test]
    fn auto_tag_skip_requires_signature_cover_rotation_model_and_vocabulary() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let dir = tempfile::tempdir().unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&dir.path().join("tags.db")).unwrap();
        let mut source = source(dir.path());
        let cancel = AtomicBool::new(false);
        save(db.connection_mut(), &source, 1, &output(), &cancel).unwrap();
        assert!(already_created(db.connection(), &source).unwrap());
        source.cover_ref = "other-cover".into();
        assert!(!already_created(db.connection(), &source).unwrap());
        source.cover_ref.clear();
        source.rotation = Rotation::from_degrees(90);
        assert!(!already_created(db.connection(), &source).unwrap());
        source.rotation = Rotation::default();
        source.signature.size += 1;
        assert!(!already_created(db.connection(), &source).unwrap());
        source.signature.size -= 1;
        for column in ["model_id", "vocab_version"] {
            db.connection()
                .execute(&format!("UPDATE auto_tag_items SET {column}='other'"), [])
                .unwrap();
            assert!(!already_created(db.connection(), &source).unwrap());
            db.connection()
                .execute(
                    &format!("UPDATE auto_tag_items SET {column}=?1"),
                    [MODEL_ID],
                )
                .unwrap();
        }
    }

    #[test]
    fn auto_tag_null_mtime_requires_creation_in_both_signature_precisions() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let dir = tempfile::tempdir().unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&dir.path().join("tags.db")).unwrap();
        let source = source(dir.path());
        let cancel = AtomicBool::new(false);
        save(db.connection_mut(), &source, 1, &output(), &cancel).unwrap();
        db.connection()
            .execute("UPDATE auto_tag_items SET mtime=NULL", [])
            .unwrap();
        assert!(!already_created(db.connection(), &source).unwrap());
        assert!(
            !created_for_signature(
                db.connection(),
                &source.item_path,
                source.signature.mtime_ms.div_euclid(1000),
                source.signature.size as i64,
                &source.cover_ref,
                source.rotation,
                true,
            )
            .unwrap()
        );
        assert_eq!(
            save(db.connection_mut(), &source, 2, &output(), &cancel).unwrap(),
            AutoTagOutcome::Created
        );
        assert!(already_created(db.connection(), &source).unwrap());
    }

    #[test]
    fn auto_tag_changed_or_missing_source_discards_without_overwriting_previous_rows() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let dir = tempfile::tempdir().unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&dir.path().join("tags.db")).unwrap();
        let source = source(dir.path());
        let cancel = AtomicBool::new(false);
        save(db.connection_mut(), &source, 1, &output(), &cancel).unwrap();
        std::fs::write(&source.signature_path, b"different size and contents").unwrap();
        assert_eq!(
            save(db.connection_mut(), &source, 2, &output(), &cancel).unwrap(),
            AutoTagOutcome::Discarded
        );
        std::fs::remove_file(&source.signature_path).unwrap();
        assert_eq!(
            save(db.connection_mut(), &source, 3, &output(), &cancel).unwrap(),
            AutoTagOutcome::Discarded
        );
        let run: i64 = db
            .connection()
            .query_row("SELECT run_id FROM auto_tag_items", [], |r| r.get(0))
            .unwrap();
        assert_eq!(run, 1);
    }

    #[test]
    fn auto_tag_cancel_never_saves_inflight_output() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let dir = tempfile::tempdir().unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&dir.path().join("tags.db")).unwrap();
        let source = source(dir.path());
        assert_eq!(
            save(
                db.connection_mut(),
                &source,
                1,
                &output(),
                &AtomicBool::new(true)
            )
            .unwrap(),
            AutoTagOutcome::Cancelled
        );
        assert_eq!(
            db.connection()
                .query_row("SELECT COUNT(*) FROM auto_tag_items", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn auto_tag_run_ids_are_persisted_and_monotonic_across_worker_connections() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tags.db");
        let mut first = crate::tags_db::TagsDb::open_at(&path).unwrap();
        assert_eq!(next_run_id(first.connection_mut(), true).unwrap(), 1);
        let mut second = crate::tags_db::TagsDb::open_at(&path).unwrap();
        assert_eq!(next_run_id(second.connection_mut(), true).unwrap(), 2);
        assert_eq!(next_run_id(first.connection_mut(), true).unwrap(), 3);
    }
}
