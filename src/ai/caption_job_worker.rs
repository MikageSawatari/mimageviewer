//! One caption job's worker thread. The App alone owns the queue and decides
//! when to send `Finish`; this worker never interprets an empty queue as EOF.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;

use super::job_item_timing::JobItemTiming;
use super::vlm_worker::{
    self, CaptionOutcome, KillHandle, LoadRequest, PROMPT_VERSION, VlmError, VlmWorkerClient,
};
use super::worker_lifetime::WorkerLifetime;
use crate::ai_caption_db::{
    CaptionDb, CaptionResult, CaptionStatus, FileSignature, SaveOutcome, SaveRequest,
};
use crate::app::book_cover::{
    BookCover, BookCoverEnv, BookCoverFailure, BookKind, ResolvedBookCover, resolve_book_cover,
};
use crate::canonical_image_loader::{
    CanonicalDecodeOptions, CanonicalImageDecode, CanonicalImageSource, decode_canonical_image,
};
use crate::rotation_db::{Rotation, RotationDb};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptionTarget {
    Image(PathBuf),
    Book { path: PathBuf, kind: BookKind },
}

impl CaptionTarget {
    pub fn path(&self) -> &Path {
        match self {
            Self::Image(path) | Self::Book { path, .. } => path,
        }
    }
}

pub struct CaptionWorkerConfig {
    /// None resolves/extracts the bundled worker on this job's thread.
    pub worker_executable: Option<PathBuf>,
    pub load: LoadRequest,
    pub model_id: String,
    pub caption_db_path: PathBuf,
    pub rotation_db_path: PathBuf,
    pub raw: crate::raw::RawDecodeContext,
    pub book_cover_env: BookCoverEnv,
}

#[derive(Debug)]
pub enum CaptionWorkerCommand {
    Item(CaptionTarget),
    Finish,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptionItemOutcome {
    Created,
    AlreadyCreated,
    Missing,
    Unconverted,
    PasswordRequired,
    VideoCover,
    Failed,
    /// A failed row was committed; unlike a retained old ok row, it needs reflection.
    FailedWritten,
    Discarded,
    Cancelled,
}

impl CaptionItemOutcome {
    fn log_word(self) -> &'static str {
        match self {
            Self::Created => "Created",
            Self::AlreadyCreated => "AlreadyCreated",
            Self::Missing => "Missing",
            Self::Unconverted => "Unconverted",
            Self::PasswordRequired => "PasswordRequired",
            Self::VideoCover => "VideoCover",
            Self::Failed => "Failed",
            Self::FailedWritten => "FailedWritten",
            Self::Discarded => "Discarded",
            Self::Cancelled => "Cancelled",
        }
    }
}

pub enum CaptionWorkerEvent {
    Started(KillHandle),
    ItemDone(CaptionItemOutcome),
    Finished(Result<(), String>),
}

/// No thread joins occur on drop. Publication of the kill handle is protected
/// together with the exit flag check, including exit before Started is polled.
pub struct CaptionWorker {
    pub commands: Sender<CaptionWorkerCommand>,
    pub events: Receiver<CaptionWorkerEvent>,
    lifetime: Arc<WorkerLifetime>,
    cancel: Arc<AtomicBool>,
}

impl CaptionWorker {
    /// Application exit, unlike the user's graceful cancel, kills immediately.
    pub fn stop_for_exit(&self) {
        self.cancel.store(true, Ordering::Release);
        self.lifetime.terminate();
        let _ = self.commands.send(CaptionWorkerCommand::Finish);
    }

    #[cfg(test)]
    pub(crate) fn test_channels(
        cancel: Arc<AtomicBool>,
    ) -> (
        Self,
        Receiver<CaptionWorkerCommand>,
        Sender<CaptionWorkerEvent>,
    ) {
        let (commands, command_rx) = mpsc::channel();
        let (event_tx, events) = mpsc::channel();
        (
            Self {
                commands,
                events,
                lifetime: Arc::new(WorkerLifetime::default()),
                cancel,
            },
            command_rx,
            event_tx,
        )
    }
}

impl Drop for CaptionWorker {
    fn drop(&mut self) {
        self.stop_for_exit();
    }
}

#[cfg(test)]
pub fn spawn_caption_worker(
    config: CaptionWorkerConfig,
    cancel: Arc<AtomicBool>,
    repaint: egui::Context,
) -> io::Result<CaptionWorker> {
    spawn_caption_worker_with_activity(config, cancel, repaint, None, None)
}

pub(crate) fn spawn_caption_worker_with_activity(
    config: CaptionWorkerConfig,
    cancel: Arc<AtomicBool>,
    repaint: egui::Context,
    activity: Option<crate::idle_prepare::owner::IdleActivity>,
    hold: Option<crate::idle_prepare::owner::IdleHold>,
) -> io::Result<CaptionWorker> {
    #[cfg(test)]
    if let Some(worker) = TEST_SPAWN.with_borrow_mut(|slot| {
        slot.as_mut()
            .map(|q| q.pop_front().expect("duplicate job start"))
    }) {
        return Ok(worker);
    }

    let (commands, command_rx) = mpsc::channel();
    let (event_tx, events) = mpsc::channel();
    let lifetime = Arc::new(WorkerLifetime::default());
    let worker_lifetime = Arc::clone(&lifetime);
    let worker_cancel = Arc::clone(&cancel);
    std::thread::Builder::new()
        .name("caption-job".into())
        .spawn(move || {
            // UI capture keeps only the setting. Resolve the default on this worker,
            // once, before any image/book rotation consumer uses the environment.
            let result = if hold.as_ref().is_some_and(|hold| {
                !hold.wait_until_quiet(|| stopped(&worker_cancel, &worker_lifetime))
            }) {
                Ok(())
            } else {
                let mut config = config;
                resolve_caption_books_root(&mut config, crate::books::default_books_root);
                run_worker(
                    &config,
                    &worker_cancel,
                    &worker_lifetime,
                    command_rx,
                    &event_tx,
                    &repaint,
                )
            };
            drop(hold);
            if let Err(error) = &result {
                crate::log!("caption_job: {error}");
            }
            // run_worker has stopped the child process. Release the activity
            // before reporting completion, even if no UI frame adopts it.
            drop(activity);
            send_event(&event_tx, &repaint, CaptionWorkerEvent::Finished(result));
        })?;
    Ok(CaptionWorker {
        commands,
        events,
        lifetime,
        cancel,
    })
}

fn resolve_caption_books_root(config: &mut CaptionWorkerConfig, default: impl FnOnce() -> PathBuf) {
    if config.book_cover_env.books_root.is_none() {
        config.book_cover_env.books_root = Some(default());
    }
}

fn send_event(
    events: &Sender<CaptionWorkerEvent>,
    repaint: &egui::Context,
    event: CaptionWorkerEvent,
) -> bool {
    let sent = events.send(event).is_ok();
    repaint.request_repaint();
    sent
}

fn stopped(cancel: &AtomicBool, lifetime: &WorkerLifetime) -> bool {
    cancel.load(Ordering::Acquire) || lifetime.exit.load(Ordering::Acquire)
}

fn run_worker(
    config: &CaptionWorkerConfig,
    cancel: &Arc<AtomicBool>,
    lifetime: &WorkerLifetime,
    commands: Receiver<CaptionWorkerCommand>,
    events: &Sender<CaptionWorkerEvent>,
    repaint: &egui::Context,
) -> Result<(), String> {
    if stopped(cancel, lifetime) {
        return Ok(());
    }
    let executable = match &config.worker_executable {
        Some(path) => path.clone(),
        None => vlm_worker::worker_executable().map_err(|error| error.to_string())?,
    };
    if stopped(cancel, lifetime) {
        return Ok(());
    }
    let mut client = VlmWorkerClient::start_at(&executable).map_err(|error| error.to_string())?;
    let kill = client.kill_handle();
    if !lifetime.publish(kill.clone()) {
        return Ok(());
    }
    if !send_event(events, repaint, CaptionWorkerEvent::Started(kill)) {
        return Ok(());
    }
    // Keep the client in this scope so every early return shuts it down too.
    let result = run_started_worker(
        config,
        cancel,
        lifetime,
        commands,
        events,
        repaint,
        &mut client,
    );
    client.shutdown();
    result
}

fn run_started_worker(
    config: &CaptionWorkerConfig,
    cancel: &Arc<AtomicBool>,
    lifetime: &WorkerLifetime,
    commands: Receiver<CaptionWorkerCommand>,
    events: &Sender<CaptionWorkerEvent>,
    repaint: &egui::Context,
    client: &mut VlmWorkerClient,
) -> Result<(), String> {
    let mut timing = JobItemTiming::new("caption", "caption_job", Instant::now());
    if stopped(cancel, lifetime) {
        return Ok(());
    }
    client.hello().map_err(|error| error.to_string())?;
    if stopped(cancel, lifetime) {
        return Ok(());
    }
    let started = Instant::now();
    let loaded = client.load(&config.load);
    stage_event("model_load", started, loaded.is_ok());
    loaded.map_err(|error| error.to_string())?;
    if stopped(cancel, lifetime) {
        return Ok(());
    }
    let db = CaptionDb::open_at(&config.caption_db_path).map_err(|error| error.to_string())?;
    let rotation = match std::fs::metadata(&config.rotation_db_path) {
        Ok(_) => Some(
            RotationDb::open_readonly_at(&config.rotation_db_path)
                .map_err(|error| error.to_string())?,
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.to_string()),
    };
    let mut request_id = 0;
    let mut discarded = 0;
    while let Ok(command) = commands.recv() {
        match command {
            CaptionWorkerCommand::Finish => break,
            CaptionWorkerCommand::Item(target) => {
                let received_at = timing.received(Instant::now());
                request_id += 1;
                let outcome = if stopped(cancel, lifetime) {
                    CaptionItemOutcome::Cancelled
                } else {
                    process_target(
                        config,
                        &db,
                        rotation.as_ref(),
                        cancel,
                        &target,
                        request_id,
                        &mut |id, width, height, rgb| client.caption(id, width, height, rgb),
                    )?
                };
                if outcome == CaptionItemOutcome::Discarded {
                    discarded += 1;
                }
                let sent = send_event(events, repaint, CaptionWorkerEvent::ItemDone(outcome));
                let done_at = Instant::now();
                timing.done(outcome.log_word(), received_at, done_at);
                if !sent {
                    break;
                }
            }
        }
    }
    if discarded != 0 {
        crate::log!("caption_job: discarded={discarded}");
    }
    timing.finish();
    Ok(())
}

fn process_target(
    config: &CaptionWorkerConfig,
    db: &CaptionDb,
    rotation: Option<&RotationDb>,
    cancel: &Arc<AtomicBool>,
    target: &CaptionTarget,
    request_id: u64,
    infer: &mut impl FnMut(u64, u32, u32, Vec<u8>) -> Result<CaptionOutcome, VlmError>,
) -> Result<CaptionItemOutcome, String> {
    if cancel.load(Ordering::Acquire) {
        return Ok(CaptionItemOutcome::Cancelled);
    }
    match target {
        CaptionTarget::Image(path) => {
            process_item(config, db, rotation, cancel, path, request_id, infer)
        }
        CaptionTarget::Book { path, kind } => {
            let started = Instant::now();
            let cover = resolve_book_cover(path, kind.clone(), &config.book_cover_env);
            stage_event(
                "cover_resolve",
                started,
                matches!(&cover, BookCover::Readable(_)),
            );
            process_book_cover(
                config,
                db,
                rotation,
                cancel,
                path,
                cover,
                request_id,
                infer,
                &mut |cover, angle| decode_book_input(config, angle, cover, cancel),
            )
        }
    }
}

/// Resolution and source-read failures never create a failed caption row.
fn process_book_cover(
    config: &CaptionWorkerConfig,
    db: &CaptionDb,
    rotation: Option<&RotationDb>,
    cancel: &Arc<AtomicBool>,
    path: &Path,
    cover: BookCover,
    request_id: u64,
    infer: &mut impl FnMut(u64, u32, u32, Vec<u8>) -> Result<CaptionOutcome, VlmError>,
    read: &mut impl FnMut(
        &ResolvedBookCover,
        Rotation,
    ) -> Result<Result<image::RgbImage, CaptionItemOutcome>, String>,
) -> Result<CaptionItemOutcome, String> {
    if cancel.load(Ordering::Acquire) {
        return Ok(CaptionItemOutcome::Cancelled);
    }
    let cover = match cover {
        BookCover::Readable(cover) => cover,
        BookCover::VideoFrame { .. } => return Ok(CaptionItemOutcome::VideoCover),
        BookCover::Unreadable(reason) => {
            return Ok(match reason {
                BookCoverFailure::Unconverted => CaptionItemOutcome::Unconverted,
                BookCoverFailure::PasswordRequired => CaptionItemOutcome::PasswordRequired,
                BookCoverFailure::Missing => CaptionItemOutcome::Missing,
                BookCoverFailure::ReadFailed => CaptionItemOutcome::Failed,
            });
        }
    };
    let rotation_key = crate::edit_source::caption_rotation_key(
        &cover.location,
        config.book_cover_env.books_root.as_deref(),
    );
    let angle = crate::edit_source::read_caption_rotation(rotation, rotation_key.as_deref())
        .map_err(|error| error.to_string())?;
    let existing = db
        .get(&path.to_string_lossy())
        .map_err(|error| error.to_string())?;
    if existing.is_some_and(|row| {
        created_for_signature(
            &row,
            cover.signature,
            &cover.cover_ref,
            angle,
            &config.model_id,
            false,
        )
    }) {
        return Ok(CaptionItemOutcome::AlreadyCreated);
    }
    let started = Instant::now();
    let decoded = read(&cover, angle);
    stage_event("image_load", started, matches!(&decoded, Ok(Ok(_))));
    if cancel.load(Ordering::Acquire) {
        return Ok(CaptionItemOutcome::Cancelled);
    }
    let rgb = match decoded? {
        Ok(rgb) => rgb,
        Err(outcome) => return Ok(outcome),
    };
    let started = Instant::now();
    let inferred = infer(request_id, rgb.width(), rgb.height(), rgb.into_raw());
    stage_event("infer", started, inferred.is_ok());
    if cancel.load(Ordering::Acquire) {
        return Ok(CaptionItemOutcome::Cancelled);
    }
    let result = match inferred.map_err(|error| error.to_string())? {
        CaptionOutcome::Ok(result) => CaptionResult::Ok {
            caption: result.caption,
            text: result.text,
            keywords: result.keywords,
        },
        CaptionOutcome::ImageFailure { message } => {
            crate::log!("caption_job: book inference: {message}");
            CaptionResult::Failed
        }
    };
    save_request(
        db,
        cancel,
        SaveRequest {
            rotation: angle,
            item_path: path.to_owned(),
            signature_path: cover.signature_path,
            signature: cover.signature,
            cover_ref: cover.cover_ref,
            model_id: config.model_id.clone(),
            prompt_version: PROMPT_VERSION,
            lang: "ja".into(),
            result,
        },
    )
}

fn decode_book_input(
    config: &CaptionWorkerConfig,
    angle: Rotation,
    cover: &ResolvedBookCover,
    cancel: &Arc<AtomicBool>,
) -> Result<Result<image::RgbImage, CaptionItemOutcome>, String> {
    decode_book_input_with_pdf(config, angle, cover, cancel, &mut |cover| {
        render_book_pdf(cover, cancel)
    })
}

fn decode_book_input_with_pdf(
    config: &CaptionWorkerConfig,
    angle: Rotation,
    cover: &ResolvedBookCover,
    cancel: &Arc<AtomicBool>,
    render_pdf: &mut impl FnMut(&ResolvedBookCover) -> io::Result<image::DynamicImage>,
) -> Result<Result<image::RgbImage, CaptionItemOutcome>, String> {
    use crate::thumb_loader::ReadLocation;
    let decoded = match &cover.location {
        ReadLocation::File(path) => {
            return decode_input_at_rotation(config, angle, path, cancel).map(|result| {
                result.map_err(|message| {
                    crate::log!("caption_job: book image decode: {message}");
                    CaptionItemOutcome::Failed
                })
            });
        }
        ReadLocation::ArchiveEntry { archive, entry } => {
            let source = match cover.preloaded_bytes.as_deref() {
                Some(bytes) => CanonicalImageSource::File {
                    path: Path::new(entry),
                    verified_bytes: Some(bytes),
                },
                None => CanonicalImageSource::ArchiveEntry {
                    archive_path: archive,
                    entry_name: entry,
                },
            };
            decode_canonical_image(source, decode_options(config, cancel))
                .map_err(|error| format!("{error:?}"))
                .and_then(|result| match result {
                    CanonicalImageDecode::Static(image) => Ok(image.image),
                    _ => Err("first-frame decode did not return a static image".into()),
                })
        }
        ReadLocation::PdfPage { .. } => match render_pdf(cover) {
            Ok(image) => Ok(image),
            Err(error) => {
                crate::log!("caption_job: book PDF render: {error}");
                return Ok(Err(pdf_failure_outcome(&error)));
            }
        },
        ReadLocation::Video(_) => return Ok(Err(CaptionItemOutcome::Failed)),
        ReadLocation::ChildCached | ReadLocation::Unreadable { .. } => {
            return Ok(Err(CaptionItemOutcome::Failed));
        }
    };
    Ok(decoded
        .map(|image| resize_rgb(&crate::capture::rotate_dynamic_image(image, angle)))
        .map_err(|message| {
            crate::log!("caption_job: book cover decode: {message}");
            CaptionItemOutcome::Failed
        }))
}

fn render_book_pdf(
    cover: &ResolvedBookCover,
    cancel: &Arc<AtomicBool>,
) -> io::Result<image::DynamicImage> {
    super::image_job_input::render_book_pdf(cover, cancel)
}

fn pdf_failure_outcome(error: &io::Error) -> CaptionItemOutcome {
    if crate::pdf_loader::is_password_required_error(error) {
        CaptionItemOutcome::PasswordRequired
    } else {
        CaptionItemOutcome::Failed
    }
}

fn decode_options<'a>(
    config: &'a CaptionWorkerConfig,
    cancel: &'a Arc<AtomicBool>,
) -> CanonicalDecodeOptions<'a> {
    super::image_job_input::decode_options(&config.raw, cancel)
}

fn resize_rgb(image: &image::DynamicImage) -> image::RgbImage {
    crate::fast_resize::resize_dynamic_fit(image, 1024, 1024, crate::fast_resize::Quality::Lanczos3)
        .into_rgb8()
}

pub(crate) fn created_for_signature(
    row: &crate::ai_caption_db::CaptionRow,
    signature: FileSignature,
    cover_ref: &str,
    angle: Rotation,
    model_id: &str,
    seconds: bool,
) -> bool {
    let actual = row.signature;
    let same_time = if seconds {
        actual.mtime_ms.div_euclid(1000) == signature.mtime_ms
    } else {
        actual.mtime_ms == signature.mtime_ms
    };
    row.status == CaptionStatus::Ok
        && same_time
        && actual.size == signature.size
        && row.cover_ref == cover_ref
        && row.rotation == angle
        && row.model_id == model_id
        && row.prompt_version == PROMPT_VERSION
}

fn process_item(
    config: &CaptionWorkerConfig,
    db: &CaptionDb,
    rotation: Option<&RotationDb>,
    cancel: &Arc<AtomicBool>,
    path: &Path,
    request_id: u64,
    infer: &mut impl FnMut(u64, u32, u32, Vec<u8>) -> Result<CaptionOutcome, VlmError>,
) -> Result<CaptionItemOutcome, String> {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(CaptionItemOutcome::Missing);
        }
        Err(error) => {
            crate::log!("caption_job: input metadata: {error}");
            return Ok(CaptionItemOutcome::Failed);
        }
    };
    let Some(signature) = FileSignature::from_metadata(&metadata) else {
        crate::log!("caption_job: unavailable input signature");
        return Ok(CaptionItemOutcome::Failed);
    };
    let key = crate::edit_source::caption_rotation_key(
        &crate::thumb_loader::ReadLocation::File(path.to_owned()),
        config.book_cover_env.books_root.as_deref(),
    );
    let angle = crate::edit_source::read_caption_rotation(rotation, key.as_deref())
        .map_err(|error| error.to_string())?;
    let existing = db
        .get(&path.to_string_lossy())
        .map_err(|error| error.to_string())?;
    if existing.is_some_and(|row| {
        created_for_signature(&row, signature, "", angle, &config.model_id, false)
    }) {
        return Ok(CaptionItemOutcome::AlreadyCreated);
    }
    process_prepared_image(
        request_id,
        &|| cancel.load(Ordering::Acquire),
        || decode_input_at_rotation(config, angle, path, cancel),
        infer,
        |result| save_result(config, db, cancel, path, signature, angle, result),
    )
}

/// Shared image decode/inference/save sequence. The idle caller bounds its read
/// marker to decode and supplies the interruptible transport and saver.
pub(crate) fn process_prepared_image(
    request_id: u64,
    interrupted: &dyn Fn() -> bool,
    decode: impl FnOnce() -> Result<Result<image::RgbImage, String>, String>,
    infer: &mut impl FnMut(u64, u32, u32, Vec<u8>) -> Result<CaptionOutcome, VlmError>,
    save: impl FnOnce(CaptionResult) -> Result<CaptionItemOutcome, String>,
) -> Result<CaptionItemOutcome, String> {
    let started = Instant::now();
    let decoded = decode();
    stage_event("image_load", started, decoded.is_ok());
    if interrupted() {
        return Ok(CaptionItemOutcome::Cancelled);
    }
    let result = match decoded? {
        Ok(rgb) => {
            let started = Instant::now();
            let inferred = infer(request_id, rgb.width(), rgb.height(), rgb.into_raw());
            stage_event("infer", started, inferred.is_ok());
            if interrupted() {
                return Ok(CaptionItemOutcome::Cancelled);
            }
            match inferred.map_err(|error| error.to_string())? {
                CaptionOutcome::Ok(result) => CaptionResult::Ok {
                    caption: result.caption,
                    text: result.text,
                    keywords: result.keywords,
                },
                CaptionOutcome::ImageFailure { message } => {
                    crate::log!("caption_job: image inference: {message}");
                    CaptionResult::Failed
                }
            }
        }
        Err(message) => {
            crate::log!("caption_job: image decode: {message}");
            CaptionResult::Failed
        }
    };
    save(result)
}

/// Outer errors are fatal DB failures; inner errors belong to just this image.
#[cfg(test)]
fn decode_input(
    config: &CaptionWorkerConfig,
    rotation: Option<&RotationDb>,
    path: &Path,
    cancel: &Arc<AtomicBool>,
) -> Result<Result<image::RgbImage, String>, String> {
    let key = crate::edit_source::caption_rotation_key(
        &crate::thumb_loader::ReadLocation::File(path.to_owned()),
        config.book_cover_env.books_root.as_deref(),
    );
    let angle = crate::edit_source::read_caption_rotation(rotation, key.as_deref())
        .map_err(|error| error.to_string())?;
    decode_input_at_rotation(config, angle, path, cancel)
}

pub(crate) fn decode_input_at_rotation(
    config: &CaptionWorkerConfig,
    angle: Rotation,
    path: &Path,
    cancel: &Arc<AtomicBool>,
) -> Result<Result<image::RgbImage, String>, String> {
    Ok(
        super::image_job_input::decode_image(path, angle, &config.raw, cancel)
            .map(|image| resize_rgb(&image)),
    )
}

fn save_result(
    config: &CaptionWorkerConfig,
    db: &CaptionDb,
    cancel: &Arc<AtomicBool>,
    path: &Path,
    signature: FileSignature,
    angle: Rotation,
    result: CaptionResult,
) -> Result<CaptionItemOutcome, String> {
    if cancel.load(Ordering::Acquire) {
        return Ok(CaptionItemOutcome::Cancelled);
    }
    save_request(
        db,
        cancel,
        image_save_request(config, path, signature, angle, result),
    )
}

pub(crate) fn image_save_request(
    config: &CaptionWorkerConfig,
    path: &Path,
    signature: FileSignature,
    angle: Rotation,
    result: CaptionResult,
) -> SaveRequest {
    SaveRequest {
        rotation: angle,
        item_path: path.to_owned(),
        signature_path: path.to_owned(),
        signature,
        cover_ref: String::new(),
        model_id: config.model_id.clone(),
        prompt_version: PROMPT_VERSION,
        lang: "ja".into(),
        result,
    }
}

fn save_request(
    db: &CaptionDb,
    cancel: &Arc<AtomicBool>,
    request: SaveRequest,
) -> Result<CaptionItemOutcome, String> {
    let failed = matches!(request.result, CaptionResult::Failed);
    let started = Instant::now();
    let saved = db.save_unless_cancelled(&request, cancel);
    stage_event("save", started, saved.is_ok());
    Ok(saved_outcome(
        saved.map_err(|error| error.to_string())?,
        failed,
    ))
}

pub(crate) fn saved_outcome(saved: Option<SaveOutcome>, failed: bool) -> CaptionItemOutcome {
    match saved {
        None => CaptionItemOutcome::Cancelled,
        Some(SaveOutcome::Discarded) => CaptionItemOutcome::Discarded,
        Some(SaveOutcome::Written) if failed => CaptionItemOutcome::FailedWritten,
        Some(SaveOutcome::Written) => CaptionItemOutcome::Created,
        Some(SaveOutcome::KeptExistingOk) => CaptionItemOutcome::Failed,
    }
}

fn stage_event(stage: &str, started: Instant, success: bool) {
    if !crate::perf::is_enabled() {
        return;
    }
    crate::perf_event!(
        "caption",
        stage,
        seq = 0,
        {
            "elapsed_ms": started.elapsed().as_secs_f64() * 1000.0,
            "success": success,
        },
    );
}

#[cfg(test)]
pub(crate) fn privacy_fixture(root: &Path, path: &Path, marker: &str) {
    let config = tests::config(root);
    let db = CaptionDb::open_at(&config.caption_db_path).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let result = crate::log_privacy_tests::content_stage("caption", || {
        process_item(&config, &db, None, &cancel, path, 1, &mut |_, _, _, _| {
            let CaptionOutcome::Ok(mut result) = tests::ok_result() else {
                unreachable!()
            };
            result.caption = marker.to_owned();
            result.text = marker.to_owned();
            result.keywords = vec![marker.to_owned()];
            Ok(CaptionOutcome::Ok(result))
        })
        .unwrap()
    });
    assert_eq!(result, CaptionItemOutcome::Created);
    let row = db.get(&path.to_string_lossy()).unwrap().unwrap();
    assert_eq!(row.caption, marker);
    assert_eq!(row.visible_text, marker);
    assert_eq!(row.keywords, vec![marker.to_owned()]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    pub(super) fn config(root: &Path) -> CaptionWorkerConfig {
        CaptionWorkerConfig {
            worker_executable: None,
            book_cover_env: BookCoverEnv::default(),
            load: LoadRequest {
                model_path: "synthetic model.gguf".into(),
                mmproj_path: "synthetic mmproj.gguf".into(),
                device_luid: "00000000:00000001".into(),
                cpu_threads: 2,
            },
            model_id: "synthetic-model".into(),
            caption_db_path: root.join("ai_caption.db"),
            rotation_db_path: root.join("rotation.db"),
            raw: crate::raw::RawDecodeContext::new(
                Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap()),
                crate::raw::RawBrightness::default(),
            ),
        }
    }

    #[test]
    fn idle_prepare_caption_worker_waits_before_child_launch_and_returns_hold() {
        for cancelled in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let (release, exit) = app.start_blocked_idle_prepare_for_test();
            let mut config = config(app.tmp.path());
            config.book_cover_env.books_root = Some(app.tmp.path().join("fictional-books"));
            config.worker_executable = Some(app.tmp.path().join("missing-fictional-worker.exe"));
            let cancel = Arc::new(AtomicBool::new(false));
            let worker = spawn_caption_worker_with_activity(
                config,
                cancel.clone(),
                egui::Context::default(),
                None,
                Some(app.idle_prepare.owner.hold()),
            )
            .unwrap();
            app.idle_prepare.owner.wait_for_hold_waiter_for_test();
            assert!(worker.events.try_recv().is_err());
            cancel.store(cancelled, Ordering::Release);
            app.idle_prepare.stop();
            release.send(()).unwrap();
            let CaptionWorkerEvent::Finished(result) = next(&worker) else {
                panic!("expected terminal result");
            };
            assert_eq!(result.is_ok(), cancelled);
            assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
            exit.recv_timeout(Duration::from_secs(10)).unwrap();
        }
    }

    fn image(root: &Path) -> PathBuf {
        let path = root.join("synthetic.png");
        image::RgbImage::from_raw(2, 1, vec![13, 10, 0, 26, 255, 128])
            .unwrap()
            .save(&path)
            .unwrap();
        path
    }

    pub(super) fn ok_result() -> CaptionOutcome {
        CaptionOutcome::Ok(vlm_worker::CaptionResult {
            content: String::new(),
            finish_reason: "stop".into(),
            caption: "synthetic caption".into(),
            text: String::new(),
            keywords: vec![" 海 ".into(), "海".into(), "海辺".into()],
            validation: vlm_worker::Validation {
                encoding_valid: true,
                ended_on_eog: true,
                json_complete: true,
                field_types: true,
                limits: true,
                token_limit: true,
                ok: true,
            },
            generated_tokens: 7,
            wall_s: 0.01,
        })
    }

    fn fake_worker() -> &'static Path {
        vlm_worker::fake_worker_for_test()
    }

    fn next(worker: &CaptionWorker) -> CaptionWorkerEvent {
        worker
            .events
            .recv_timeout(Duration::from_secs(20))
            .expect("worker completion")
    }

    #[test]
    fn fake_job_saves_rotated_rgb_then_skips_and_waits_for_app_finish() {
        let temp = tempfile::tempdir().unwrap();
        let mut config = config(temp.path());
        config.worker_executable = Some(fake_worker().to_owned());
        let path = image(temp.path());
        let rotations = RotationDb::open_at(&config.rotation_db_path).unwrap();
        rotations.set(&path, Rotation::Cw90).unwrap();
        use crate::idle_prepare::{
            decision::{AppReason, Policy},
            owner::IdlePrepareOwner,
        };
        let owner = IdlePrepareOwner::new(Policy::default(), &[]);
        let worker = spawn_caption_worker_with_activity(
            config,
            Arc::new(AtomicBool::new(false)),
            egui::Context::default(),
            Some(owner.activity(AppReason::LocalAi)),
            None,
        )
        .unwrap();
        worker
            .commands
            .send(CaptionWorkerCommand::Item(CaptionTarget::Image(
                path.clone(),
            )))
            .unwrap();
        assert!(matches!(next(&worker), CaptionWorkerEvent::Started(_)));
        assert_eq!(owner.activity_count_for_test(AppReason::LocalAi), 1);
        assert!(matches!(
            next(&worker),
            CaptionWorkerEvent::ItemDone(CaptionItemOutcome::Created)
        ));
        let db = CaptionDb::open_at(temp.path().join("ai_caption.db")).unwrap();
        let row = db.get(&path.to_string_lossy()).unwrap().unwrap();
        assert_eq!(row.caption, "0d0a001aff80");
        assert_eq!(row.keywords, ["binary"]);
        worker
            .commands
            .send(CaptionWorkerCommand::Item(CaptionTarget::Image(path)))
            .unwrap();
        assert!(matches!(
            next(&worker),
            CaptionWorkerEvent::ItemDone(CaptionItemOutcome::AlreadyCreated)
        ));
        assert!(matches!(
            worker.events.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        assert_eq!(owner.activity_count_for_test(AppReason::LocalAi), 1);
        worker.commands.send(CaptionWorkerCommand::Finish).unwrap();
        assert!(matches!(
            next(&worker),
            CaptionWorkerEvent::Finished(Ok(()))
        ));
        assert_eq!(owner.activity_count_for_test(AppReason::LocalAi), 0);
    }

    #[test]
    fn worker_preprocessing_rotates_and_never_upscales_or_exceeds_1024() {
        let temp = tempfile::tempdir().unwrap();
        let config = config(temp.path());
        let cancel = Arc::new(AtomicBool::new(false));
        let path = image(temp.path());
        let rotation = RotationDb::open_at(&config.rotation_db_path).unwrap();
        rotation.set(&path, Rotation::Cw90).unwrap();
        let rgb = decode_input(&config, Some(&rotation), &path, &cancel)
            .unwrap()
            .unwrap();
        assert_eq!(rgb.dimensions(), (1, 2));
        assert_eq!(rgb.into_raw(), [13, 10, 0, 26, 255, 128]);
        image::RgbImage::new(2048, 1024).save(&path).unwrap();
        let rgb = decode_input(&config, Some(&rotation), &path, &cancel)
            .unwrap()
            .unwrap();
        assert_eq!(rgb.dimensions(), (512, 1024));
    }

    #[test]
    fn caption_rotation_image_skip_and_saved_angle_follow_current_input() {
        let tmp = tempfile::tempdir().unwrap();
        let config = config(tmp.path());
        let path = image(tmp.path());
        let db = CaptionDb::open_at(&config.caption_db_path).unwrap();
        let rotations = RotationDb::open_at(&config.rotation_db_path).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        for angle in [
            Rotation::None,
            Rotation::Cw90,
            Rotation::Cw180,
            Rotation::Cw270,
        ] {
            rotations.set(&path, angle).unwrap();
            let mut infer = |_, width, height, _| {
                assert_eq!(
                    (width, height),
                    if matches!(angle, Rotation::Cw90 | Rotation::Cw270) {
                        (1, 2)
                    } else {
                        (2, 1)
                    }
                );
                Ok(ok_result())
            };
            assert_eq!(
                process_item(
                    &config,
                    &db,
                    Some(&rotations),
                    &cancel,
                    &path,
                    1,
                    &mut infer
                )
                .unwrap(),
                CaptionItemOutcome::Created
            );
            assert_eq!(
                db.get(&path.to_string_lossy()).unwrap().unwrap().rotation,
                angle
            );
            assert_eq!(
                process_item(
                    &config,
                    &db,
                    Some(&rotations),
                    &cancel,
                    &path,
                    2,
                    &mut |_, _, _, _| panic!("matching orientation inferred")
                )
                .unwrap(),
                CaptionItemOutcome::AlreadyCreated
            );
        }
    }

    #[test]
    fn caption_rotation_book_zip_and_pdf_share_desktop_keys_and_capture_inference_angle() {
        let tmp = tempfile::tempdir().unwrap();
        let config = config(tmp.path());
        let source = image(tmp.path());
        let cancel = Arc::new(AtomicBool::new(false));
        let db = CaptionDb::open_at(&config.caption_db_path).unwrap();
        let rotations = RotationDb::open_at(&config.rotation_db_path).unwrap();
        for pdf in [false, true] {
            let book = tmp.path().join(if pdf { "book.pdf" } else { "book.zip" });
            std::fs::write(&book, b"book source").unwrap();
            let item = if pdf {
                crate::grid_item::GridItem::PdfPage {
                    pdf_path: book.clone(),
                    page_num: 2,
                    content_type: None,
                }
            } else {
                crate::grid_item::GridItem::ZipImage {
                    zip_path: book.clone(),
                    entry_name: "nested/cover.png".into(),
                }
            };
            let key = crate::edit_source::page_key_for_grid_item(&item).unwrap();
            let cover = || {
                let BookCover::Readable(mut cover) = book_cover(
                    &book,
                    if pdf {
                        "#page=2"
                    } else {
                        "#entry=nested/cover.png"
                    },
                ) else {
                    unreachable!()
                };
                cover.location = if pdf {
                    crate::thumb_loader::ReadLocation::PdfPage {
                        pdf: book.clone(),
                        page: 2,
                    }
                } else {
                    crate::thumb_loader::ReadLocation::ArchiveEntry {
                        archive: book.clone(),
                        entry: "nested/cover.png".into(),
                    }
                };
                cover.preloaded_bytes = Some(std::fs::read(&source).unwrap());
                assert_eq!(
                    crate::edit_source::caption_rotation_key(&cover.location, None).as_deref(),
                    Some(key.as_str())
                );
                BookCover::Readable(cover)
            };
            for angle in [
                Rotation::None,
                Rotation::Cw90,
                Rotation::Cw180,
                Rotation::Cw270,
            ] {
                rotations.set_key(&key, angle).unwrap();
                let mut decode = |cover: &ResolvedBookCover, captured| {
                    assert_eq!(captured, angle);
                    if pdf {
                        // The PDF raster is injected at the render boundary; no native helper is launched.
                        decode_book_input_with_pdf(&config, captured, cover, &cancel, &mut |_| {
                            Ok(image::open(&source).unwrap())
                        })
                    } else {
                        decode_book_input(&config, captured, cover, &cancel)
                    }
                };
                assert_eq!(
                    process_book_cover(
                        &config,
                        &db,
                        Some(&rotations),
                        &cancel,
                        &book,
                        cover(),
                        1,
                        &mut |_, width, height, bytes| {
                            let expected = crate::capture::rotate_dynamic_image(
                                image::open(&source).unwrap(),
                                angle,
                            )
                            .into_rgb8();
                            assert_eq!((width, height), expected.dimensions());
                            assert_eq!(bytes, expected.into_raw());
                            // A concurrent later edit must not relabel the input already inferred.
                            rotations.set_key(&key, angle.rotate_cw()).unwrap();
                            Ok(ok_result())
                        },
                        &mut decode
                    )
                    .unwrap(),
                    CaptionItemOutcome::Created
                );
                assert_eq!(
                    db.get(&book.to_string_lossy()).unwrap().unwrap().rotation,
                    angle
                );
                rotations.set_key(&key, angle).unwrap();
                assert_eq!(
                    process_book_cover(
                        &config,
                        &db,
                        Some(&rotations),
                        &cancel,
                        &book,
                        cover(),
                        2,
                        &mut |_, _, _, _| panic!("matching book inferred"),
                        &mut |_, _| panic!("matching book decoded")
                    )
                    .unwrap(),
                    CaptionItemOutcome::AlreadyCreated
                );
            }
        }
    }

    #[test]
    fn caption_rotation_compiled_physical_pages_always_use_zero() {
        let tmp = tempfile::tempdir().unwrap();
        let mut config = config(tmp.path());
        let root = tmp.path().join("shelf");
        let book = root.join("book");
        std::fs::create_dir_all(&book).unwrap();
        let path = image(&book);
        assert!(config.book_cover_env.books_root.is_none());
        // Exercise the worker's default-root boundary without writing to the real bookshelf.
        resolve_caption_books_root(&mut config, || root);
        resolve_caption_books_root(&mut config, || panic!("resolved root must be reused"));
        let rotations = RotationDb::open_at(&config.rotation_db_path).unwrap();
        rotations.set(&path, Rotation::Cw90).unwrap();
        let db = CaptionDb::open_at(&config.caption_db_path).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        assert_eq!(
            process_item(
                &config,
                &db,
                Some(&rotations),
                &cancel,
                &path,
                1,
                &mut |_, width, height, _| {
                    assert_eq!((width, height), (2, 1));
                    Ok(ok_result())
                }
            )
            .unwrap(),
            CaptionItemOutcome::Created
        );
        assert_eq!(
            db.get(&path.to_string_lossy()).unwrap().unwrap().rotation,
            Rotation::None
        );
    }

    #[test]
    fn failed_items_retry_and_never_replace_existing_ok() {
        let temp = tempfile::tempdir().unwrap();
        let mut config = config(temp.path());
        let db = CaptionDb::open_at(&config.caption_db_path).unwrap();
        let path = image(temp.path());
        let cancel = Arc::new(AtomicBool::new(false));
        let mut failed = |_, _, _, _| {
            Ok(CaptionOutcome::ImageFailure {
                message: "synthetic failure".into(),
            })
        };
        assert_eq!(
            process_item(&config, &db, None, &cancel, &path, 1, &mut failed).unwrap(),
            CaptionItemOutcome::FailedWritten
        );
        assert_eq!(
            db.get(&path.to_string_lossy()).unwrap().unwrap().status,
            CaptionStatus::Failed
        );
        assert_eq!(
            process_item(&config, &db, None, &cancel, &path, 2, &mut |_, _, _, _| Ok(
                ok_result()
            ))
            .unwrap(),
            CaptionItemOutcome::Created
        );
        let row = db.get(&path.to_string_lossy()).unwrap().unwrap();
        assert_eq!(row.keywords, ["海", "海辺"]);
        config.model_id = "other model".into();
        assert_eq!(
            process_item(&config, &db, None, &cancel, &path, 3, &mut failed).unwrap(),
            CaptionItemOutcome::Failed
        );
        assert_eq!(db.get(&path.to_string_lossy()).unwrap().unwrap(), row);
    }

    #[test]
    fn cancellation_after_inference_and_source_change_discard_without_writing() {
        let temp = tempfile::tempdir().unwrap();
        let config = config(temp.path());
        let db = CaptionDb::open_at(&config.caption_db_path).unwrap();
        let path = image(temp.path());
        let cancel = Arc::new(AtomicBool::new(false));
        let result = process_item(&config, &db, None, &cancel, &path, 1, &mut |_, _, _, _| {
            cancel.store(true, Ordering::Release);
            Ok(ok_result())
        })
        .unwrap();
        assert_eq!(result, CaptionItemOutcome::Cancelled);
        assert!(db.get(&path.to_string_lossy()).unwrap().is_none());
        cancel.store(false, Ordering::Release);
        let result = process_item(&config, &db, None, &cancel, &path, 2, &mut |_, _, _, _| {
            std::fs::write(&path, b"changed source").unwrap();
            Ok(ok_result())
        })
        .unwrap();
        assert_eq!(result, CaptionItemOutcome::Discarded);
        assert!(db.get(&path.to_string_lossy()).unwrap().is_none());
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            process_item(
                &config,
                &db,
                None,
                &cancel,
                &path,
                3,
                &mut |_, _, _, _| panic!("missing input inferred")
            )
            .unwrap(),
            CaptionItemOutcome::Missing
        );
    }

    #[test]
    fn fatal_inference_and_database_failure_stop_the_item_pipeline() {
        let temp = tempfile::tempdir().unwrap();
        let config = config(temp.path());
        let db = CaptionDb::open_at(&config.caption_db_path).unwrap();
        let path = image(temp.path());
        let cancel = Arc::new(AtomicBool::new(false));
        let result = process_item(&config, &db, None, &cancel, &path, 1, &mut |_, _, _, _| {
            Err(VlmError::Fatal("synthetic fatal".into()))
        });
        assert!(result.unwrap_err().contains("synthetic fatal"));
        assert!(db.get(&path.to_string_lossy()).unwrap().is_none());
        let result = process_item(&config, &db, None, &cancel, &path, 2, &mut |_, _, _, _| {
            rusqlite::Connection::open(&config.caption_db_path)
                .unwrap()
                .execute_batch("DROP TABLE captions")
                .unwrap();
            Ok(ok_result())
        });
        assert!(result.is_err());
    }

    #[test]
    fn undecodable_input_saves_failed_and_old_prompt_does_not_skip() {
        let temp = tempfile::tempdir().unwrap();
        let config = config(temp.path());
        let db = CaptionDb::open_at(&config.caption_db_path).unwrap();
        let path = image(temp.path());
        let cancel = Arc::new(AtomicBool::new(false));
        let signature = FileSignature::from_metadata(&std::fs::metadata(&path).unwrap()).unwrap();
        db.save(&SaveRequest {
            rotation: crate::rotation_db::Rotation::None,
            item_path: path.clone(),
            signature_path: path.clone(),
            signature,
            cover_ref: String::new(),
            model_id: config.model_id.clone(),
            prompt_version: PROMPT_VERSION - 1,
            lang: "ja".into(),
            result: CaptionResult::Ok {
                caption: "old prompt".into(),
                text: String::new(),
                keywords: Vec::new(),
            },
        })
        .unwrap();
        assert_eq!(
            process_item(&config, &db, None, &cancel, &path, 1, &mut |_, _, _, _| Ok(
                ok_result()
            ))
            .unwrap(),
            CaptionItemOutcome::Created
        );
        db.delete(&path.to_string_lossy()).unwrap();
        std::fs::write(&path, b"synthetic invalid PNG").unwrap();
        assert_eq!(
            process_item(
                &config,
                &db,
                None,
                &cancel,
                &path,
                2,
                &mut |_, _, _, _| panic!("undecodable input inferred")
            )
            .unwrap(),
            CaptionItemOutcome::FailedWritten
        );
        assert_eq!(
            db.get(&path.to_string_lossy()).unwrap().unwrap().status,
            CaptionStatus::Failed
        );
    }

    #[test]
    fn startup_cancel_prevents_resolution_and_spawn_and_missing_worker_reports_failure() {
        let temp = tempfile::tempdir().unwrap();
        let mut config = config(temp.path());
        config.worker_executable = Some(temp.path().join("does-not-exist.exe"));
        let worker = spawn_caption_worker(
            config,
            Arc::new(AtomicBool::new(true)),
            egui::Context::default(),
        )
        .unwrap();
        assert!(matches!(
            next(&worker),
            CaptionWorkerEvent::Finished(Ok(()))
        ));
        let mut config = self::config(temp.path());
        config.worker_executable = Some(temp.path().join("does-not-exist.exe"));
        let worker = spawn_caption_worker(
            config,
            Arc::new(AtomicBool::new(false)),
            egui::Context::default(),
        )
        .unwrap();
        assert!(matches!(
            next(&worker),
            CaptionWorkerEvent::Finished(Err(_))
        ));
    }

    #[test]
    fn exit_before_or_after_kill_publication_terminates_the_same_worker() {
        for exit_first in [true, false] {
            let client = VlmWorkerClient::start_at(fake_worker()).unwrap();
            let kill = client.kill_handle();
            let lifetime = WorkerLifetime::default();
            if exit_first {
                lifetime.terminate();
                assert!(!lifetime.publish(kill.clone()));
            } else {
                assert!(lifetime.publish(kill.clone()));
                lifetime.terminate();
            }
            assert!(kill.is_killed());
            assert!(!client.is_usable());
        }
    }
    fn book_cover(source: &Path, cover_ref: &str) -> BookCover {
        BookCover::Readable(ResolvedBookCover {
            location: crate::thumb_loader::ReadLocation::File(source.to_owned()),
            signature_path: source.to_owned(),
            signature: FileSignature::from_metadata(&std::fs::metadata(source).unwrap()).unwrap(),
            cover_ref: cover_ref.into(),
            epub_read: None,
            pdf_password: None,
            preloaded_bytes: None,
            persistent_source: crate::folder_thumb_pins::FolderPinSource::File {
                rel: source.file_name().unwrap().to_string_lossy().into_owned(),
                kind: crate::folder_thumb_pins::FileKind::Image,
            },
            rotation_key: None,
            cover_crop: None,
            edit_preview_key: None,
            zip_dir_prefix: None,
            auto_cover_crop: Err(crate::thumb_loader::AutoCoverSkip::Off),
        })
    }

    #[test]
    fn video_only_book_cover_caption_decode_does_not_read_video_or_render_pdf() {
        let temp = tempfile::tempdir().unwrap();
        let config = config(temp.path());
        let source = image(temp.path());
        let BookCover::Readable(mut cover) = book_cover(&source, "") else {
            unreachable!()
        };
        cover.location = crate::thumb_loader::ReadLocation::Video(temp.path().join("unread.mp4"));
        let cancel = Arc::new(AtomicBool::new(false));
        let result =
            decode_book_input_with_pdf(&config, Rotation::None, &cover, &cancel, &mut |_| {
                panic!("video must not render PDF")
            })
            .unwrap();
        assert!(matches!(result, Err(CaptionItemOutcome::Failed)));
        assert!(
            super::super::image_job_input::decode_cover(
                &cover,
                Rotation::None,
                &config.raw,
                &cancel
            )
            .is_err()
        );
    }

    #[test]
    fn book_job_saves_folder_key_cover_signature_and_recreates_changed_cover() {
        let temp = tempfile::tempdir().unwrap();
        let config = config(temp.path());
        let db = CaptionDb::open_at(&config.caption_db_path).unwrap();
        let source = image(temp.path());
        let folder = temp.path();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut calls = 0;
        let mut infer = |_, _, _, _| {
            calls += 1;
            Ok(ok_result())
        };
        let mut read =
            |cover: &ResolvedBookCover, angle| decode_book_input(&config, angle, cover, &cancel);
        assert_eq!(
            process_book_cover(
                &config,
                &db,
                None,
                &cancel,
                folder,
                book_cover(&source, "synthetic.png"),
                1,
                &mut infer,
                &mut read
            )
            .unwrap(),
            CaptionItemOutcome::Created
        );
        let row = db.get(&folder.to_string_lossy()).unwrap().unwrap();
        assert_eq!(row.cover_ref, "synthetic.png");
        assert_eq!(
            row.signature,
            FileSignature::from_metadata(&std::fs::metadata(&source).unwrap()).unwrap()
        );
        assert_eq!(row.model_id, config.model_id);
        assert_eq!(row.prompt_version, PROMPT_VERSION);
        assert!(db.get(&source.to_string_lossy()).unwrap().is_none());
        assert_eq!(
            process_book_cover(
                &config,
                &db,
                None,
                &cancel,
                folder,
                book_cover(&source, "synthetic.png"),
                2,
                &mut infer,
                &mut |_, _| panic!("unchanged book decoded")
            )
            .unwrap(),
            CaptionItemOutcome::AlreadyCreated
        );
        assert_eq!(
            process_book_cover(
                &config,
                &db,
                None,
                &cancel,
                folder,
                book_cover(&source, "different.png"),
                3,
                &mut infer,
                &mut read
            )
            .unwrap(),
            CaptionItemOutcome::Created
        );
        assert_eq!(calls, 2);
        assert_eq!(
            db.get(&folder.to_string_lossy())
                .unwrap()
                .unwrap()
                .cover_ref,
            "different.png"
        );
    }

    #[test]
    fn book_job_uses_original_container_signature_not_converted_read_path() {
        let temp = tempfile::tempdir().unwrap();
        let config = config(temp.path());
        let db = CaptionDb::open_at(&config.caption_db_path).unwrap();
        let original = temp.path().join("original.7z");
        std::fs::write(&original, b"original archive").unwrap();
        let source = image(temp.path());
        let mut cover = match book_cover(&source, "#entry=normalized/001.png") {
            BookCover::Readable(cover) => cover,
            _ => unreachable!(),
        };
        cover.signature_path = original.clone();
        cover.signature =
            FileSignature::from_metadata(&std::fs::metadata(&original).unwrap()).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let result = process_book_cover(
            &config,
            &db,
            None,
            &cancel,
            &original,
            BookCover::Readable(cover),
            1,
            &mut |_, _, _, _| Ok(ok_result()),
            &mut |cover, angle| decode_book_input(&config, angle, cover, &cancel),
        )
        .unwrap();
        assert_eq!(result, CaptionItemOutcome::Created);
        let row = db.get(&original.to_string_lossy()).unwrap().unwrap();
        assert_eq!(row.cover_ref, "#entry=normalized/001.png");
        assert_eq!(row.signature.size, 16);
    }

    #[test]
    fn book_job_unreadable_unconverted_password_and_video_never_read_infer_or_save() {
        let temp = tempfile::tempdir().unwrap();
        let config = config(temp.path());
        let db = CaptionDb::open_at(&config.caption_db_path).unwrap();
        let source = image(temp.path());
        let cancel = Arc::new(AtomicBool::new(false));
        let cases = [
            (
                BookCover::Unreadable(BookCoverFailure::Unconverted),
                CaptionItemOutcome::Unconverted,
            ),
            (
                BookCover::Unreadable(BookCoverFailure::PasswordRequired),
                CaptionItemOutcome::PasswordRequired,
            ),
            (
                BookCover::Unreadable(BookCoverFailure::Missing),
                CaptionItemOutcome::Missing,
            ),
            (
                BookCover::Unreadable(BookCoverFailure::ReadFailed),
                CaptionItemOutcome::Failed,
            ),
            (
                BookCover::VideoFrame {
                    cover_ref: "movie.mp4#frame=10".into(),
                    signature_path: source.clone(),
                    signature: FileSignature::from_metadata(&std::fs::metadata(&source).unwrap())
                        .unwrap(),
                },
                CaptionItemOutcome::VideoCover,
            ),
        ];
        for (cover, expected) in cases {
            assert_eq!(
                process_book_cover(
                    &config,
                    &db,
                    None,
                    &cancel,
                    temp.path(),
                    cover,
                    1,
                    &mut |_, _, _, _| panic!("unreadable book inferred"),
                    &mut |_, _| panic!("unreadable book decoded")
                )
                .unwrap(),
                expected
            );
            assert!(db.get(&temp.path().to_string_lossy()).unwrap().is_none());
        }
    }

    #[test]
    fn book_job_decode_failures_do_not_save_and_pdf_password_errors_are_classified() {
        let temp = tempfile::tempdir().unwrap();
        let config = config(temp.path());
        let db = CaptionDb::open_at(&config.caption_db_path).unwrap();
        let source = image(temp.path());
        let cancel = Arc::new(AtomicBool::new(false));
        for message in [
            "Password required",
            "wrong password",
            "page not found",
            "PDF render failed",
        ] {
            let expected = if message.contains("assword") {
                CaptionItemOutcome::PasswordRequired
            } else {
                CaptionItemOutcome::Failed
            };
            let result = process_book_cover(
                &config,
                &db,
                None,
                &cancel,
                temp.path(),
                book_cover(&source, "book.pdf#page=3"),
                1,
                &mut |_, _, _, _| panic!("failed PDF inferred"),
                &mut |_, _| Ok(Err(pdf_failure_outcome(&io::Error::other(message)))),
            )
            .unwrap();
            assert_eq!(result, expected);
            assert!(db.get(&temp.path().to_string_lossy()).unwrap().is_none());
        }
        std::fs::write(&source, b"invalid PNG").unwrap();
        assert_eq!(
            process_book_cover(
                &config,
                &db,
                None,
                &cancel,
                temp.path(),
                book_cover(&source, "synthetic.png"),
                2,
                &mut |_, _, _, _| panic!("bad cover inferred"),
                &mut |cover, angle| decode_book_input(&config, angle, cover, &cancel)
            )
            .unwrap(),
            CaptionItemOutcome::Failed
        );
        assert!(db.get(&temp.path().to_string_lossy()).unwrap().is_none());
    }

    #[test]
    fn book_job_cancel_after_read_and_inference_and_source_change_prevents_save() {
        let temp = tempfile::tempdir().unwrap();
        let config = config(temp.path());
        let db = CaptionDb::open_at(&config.caption_db_path).unwrap();
        let source = image(temp.path());
        let cancel = Arc::new(AtomicBool::new(false));
        assert_eq!(
            process_book_cover(
                &config,
                &db,
                None,
                &cancel,
                temp.path(),
                book_cover(&source, "synthetic.png"),
                1,
                &mut |_, _, _, _| panic!("cancelled read inferred"),
                &mut |_, _| {
                    cancel.store(true, Ordering::Release);
                    Ok(Ok(image::RgbImage::new(1, 1)))
                }
            )
            .unwrap(),
            CaptionItemOutcome::Cancelled
        );
        cancel.store(false, Ordering::Release);
        assert_eq!(
            process_book_cover(
                &config,
                &db,
                None,
                &cancel,
                temp.path(),
                book_cover(&source, "synthetic.png"),
                2,
                &mut |_, _, _, _| {
                    cancel.store(true, Ordering::Release);
                    Ok(ok_result())
                },
                &mut |cover, angle| decode_book_input(&config, angle, cover, &cancel)
            )
            .unwrap(),
            CaptionItemOutcome::Cancelled
        );
        cancel.store(false, Ordering::Release);
        assert_eq!(
            process_book_cover(
                &config,
                &db,
                None,
                &cancel,
                temp.path(),
                book_cover(&source, "synthetic.png"),
                3,
                &mut |_, _, _, _| {
                    std::fs::write(&source, b"changed").unwrap();
                    Ok(ok_result())
                },
                &mut |cover, angle| decode_book_input(&config, angle, cover, &cancel)
            )
            .unwrap(),
            CaptionItemOutcome::Discarded
        );
        assert!(db.get(&temp.path().to_string_lossy()).unwrap().is_none());
    }

    #[test]
    fn book_job_preloaded_archive_image_uses_entry_extension_and_captured_rotation() {
        let temp = tempfile::tempdir().unwrap();
        let config = config(temp.path());
        let source = image(temp.path());
        let rotation = RotationDb::open_at(&config.rotation_db_path).unwrap();
        rotation.set(&source, Rotation::Cw90).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut cover = match book_cover(&source, "#entry=cover.png") {
            BookCover::Readable(cover) => cover,
            _ => unreachable!(),
        };
        assert_eq!(
            decode_book_input(&config, Rotation::Cw90, &cover, &cancel)
                .unwrap()
                .unwrap()
                .dimensions(),
            (1, 2)
        );
        cover.location = crate::thumb_loader::ReadLocation::ArchiveEntry {
            archive: temp.path().join("missing.zip"),
            entry: "cover.png".into(),
        };
        cover.preloaded_bytes = Some(std::fs::read(&source).unwrap());
        let rgb = decode_book_input(&config, Rotation::None, &cover, &cancel)
            .unwrap()
            .unwrap();
        assert_eq!(rgb.dimensions(), (2, 1));
        assert_eq!(rgb.into_raw(), [13, 10, 0, 26, 255, 128]);
    }

    #[test]
    fn fake_book_job_resolves_folder_cover_and_saves_book_key() {
        let temp = tempfile::tempdir().unwrap();
        let mut config = config(temp.path());
        config.worker_executable = Some(fake_worker().to_owned());
        let source = image(temp.path());
        let worker = spawn_caption_worker(
            config,
            Arc::new(AtomicBool::new(false)),
            egui::Context::default(),
        )
        .unwrap();
        worker
            .commands
            .send(CaptionWorkerCommand::Item(CaptionTarget::Book {
                path: temp.path().to_owned(),
                kind: BookKind::Folder,
            }))
            .unwrap();
        assert!(matches!(next(&worker), CaptionWorkerEvent::Started(_)));
        assert!(matches!(
            next(&worker),
            CaptionWorkerEvent::ItemDone(CaptionItemOutcome::Created)
        ));
        let db = CaptionDb::open_at(temp.path().join("ai_caption.db")).unwrap();
        let row = db.get(&temp.path().to_string_lossy()).unwrap().unwrap();
        assert_eq!(row.cover_ref, "synthetic.png");
        assert_eq!(row.caption, "0d0a001aff80");
        assert!(db.get(&source.to_string_lossy()).unwrap().is_none());
        worker.commands.send(CaptionWorkerCommand::Finish).unwrap();
        assert!(matches!(
            next(&worker),
            CaptionWorkerEvent::Finished(Ok(()))
        ));
    }
}

#[cfg(test)]
std::thread_local! { static TEST_SPAWN: std::cell::RefCell<Option<std::collections::VecDeque<CaptionWorker>>> = const { std::cell::RefCell::new(None) }; }
#[cfg(test)]
pub(crate) fn with_spawn_for_test<T>(worker: CaptionWorker, run: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_SPAWN.with_borrow_mut(|s| *s = None);
        }
    }
    TEST_SPAWN.with_borrow_mut(|s| {
        assert!(s.is_none());
        *s = Some([worker].into());
    });
    let _reset = Reset;
    let result = run();
    TEST_SPAWN.with_borrow(|s| assert!(s.as_ref().unwrap().is_empty(), "job never started"));
    result
}
