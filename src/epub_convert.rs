//! Background-only EPUB conversion. S2b will own scheduling and call this API.
//! A `ConvertedPdfVerifier` is mandatory: S2b must inject PDFium's
//! `pdf_loader::verify_converted_pdf` before wiring this runner to the app.
//! The S2a byte-level placeholder is available only to tests.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::epub_cache::{
    self, EpubCache, GenerationRow, PublishOutcome, ReservedOutput, SourceGuard, WriteDenyingSource,
};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Parse,
    Extract,
    Init,
    Print,
    Merge,
    Verify,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Success,
    Drm,
    Invalid,
    Webview2Missing,
    Webview2Unsupported,
    RenderFailed,
    Timeout,
}

// Kept locally because the worker is a standalone package, not a core dependency.
// Exact serde field names mirror crates/epub-pdf-worker/src/protocol.rs.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum WorkerEvent {
    Progress {
        phase: Phase,
        done: usize,
        total: usize,
        #[serde(default)]
        pages: Option<usize>,
    },
    Result {
        status: Status,
        exit_code: i32,
        page_count: usize,
        direction: String,
        layout: String,
        profile: String,
        blocked_requests: usize,
        message: String,
    },
}

#[derive(Clone, Debug)]
pub struct ConvertProgress {
    pub phase: Phase,
    pub done: usize,
    pub total: usize,
    pub pages: Option<usize>,
}

#[derive(Debug)]
pub enum EpubConvertError {
    Drm,
    Invalid,
    WebView2Missing,
    WebView2Unsupported,
    RenderFailed,
    Timeout,
    SourceBusy,
    SourceChanged,
    ExistingPdf,
    Unavailable(String),
    Cancelled,
    Protocol,
    InvalidPdf,
    Io(io::Error),
    Cache(epub_cache::CacheError),
}

impl From<io::Error> for EpubConvertError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
impl From<epub_cache::CacheError> for EpubConvertError {
    fn from(error: epub_cache::CacheError) -> Self {
        Self::Cache(error)
    }
}

pub type ConvertResult = Result<PublishOutcome, EpubConvertError>;

#[derive(Debug)]
pub struct SavedPdf {
    pub path: PathBuf,
    pub reused_cache: bool,
    pub user_data_errors: Vec<String>,
    pub(crate) metadata: SavedPdfMetadata,
}

/// The post-publication worker tail's authoritative destination state. An error is
/// deliberately distinct from an empty scope, so UI owners never erase on read failure.
#[derive(Clone, Debug)]
pub(crate) struct SavedPdfMetadata {
    pub(crate) destination_root: String,
    pub(crate) presence: Result<crate::content_identity::RestorePresence, String>,
    pub(crate) store_mutations: crate::rename_key_migration::StoreMutationEffects,
}

#[cfg(test)]
impl Default for SavedPdfMetadata {
    fn default() -> Self {
        Self {
            destination_root: String::new(),
            presence: Ok(Default::default()),
            store_mutations: Default::default(),
        }
    }
}

/// A finished PDF in the parent-owned work directory. The verifier accepts this
/// token so logical EPUB paths cannot bypass generation resolution.
pub struct SiblingOutput {
    part_path: PathBuf,
}

impl SiblingOutput {
    pub fn part_path(&self) -> &Path {
        &self.part_path
    }
}

/// Verifies the finished worker output before it is promoted or published.
pub trait ConvertedPdfVerifier: Send + Sync {
    fn verify(
        &self,
        output: &ReservedOutput,
        pages: usize,
        cancel: &CancelToken,
    ) -> Result<(), EpubConvertError>;

    fn verify_sibling(
        &self,
        output: &SiblingOutput,
        pages: usize,
        cancel: &CancelToken,
    ) -> Result<(), EpubConvertError>;
}

/// Production verifier. `verify` blocks on the PDF pool; run it only on a worker thread.
pub struct PdfiumConvertedPdfVerifier;

impl ConvertedPdfVerifier for PdfiumConvertedPdfVerifier {
    fn verify(
        &self,
        output: &ReservedOutput,
        pages: usize,
        cancel: &CancelToken,
    ) -> Result<(), EpubConvertError> {
        crate::pdf_loader::verify_converted_pdf_with_cancel(output, pages, Some(cancel.pool_flag()))
    }

    fn verify_sibling(
        &self,
        output: &SiblingOutput,
        pages: usize,
        cancel: &CancelToken,
    ) -> Result<(), EpubConvertError> {
        crate::pdf_loader::verify_sibling_pdf_with_cancel(output, pages, Some(cancel.pool_flag()))
    }
}

#[derive(Clone)]
pub struct CancelToken {
    inner: Arc<CancelInner>,
}

struct CancelInner {
    cancelled: Arc<AtomicBool>,
    #[cfg(windows)]
    event: std::os::windows::io::OwnedHandle,
}

impl CancelToken {
    pub fn new() -> io::Result<Self> {
        #[cfg(windows)]
        let event = {
            use std::os::windows::io::FromRawHandle as _;
            use windows::Win32::System::Threading::CreateEventW;
            let handle = unsafe { CreateEventW(None, true, false, None) }
                .map_err(|error| io::Error::other(error.to_string()))?;
            unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(handle.0) }
        };
        Ok(Self {
            inner: Arc::new(CancelInner {
                cancelled: Arc::new(AtomicBool::new(false)),
                #[cfg(windows)]
                event,
            }),
        })
    }

    pub fn cancel(&self) {
        self.inner.cancelled.store(true, Ordering::Release);
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle as _;
            use windows::Win32::Foundation::HANDLE;
            use windows::Win32::System::Threading::SetEvent;
            let _ = unsafe { SetEvent(HANDLE(self.inner.event.as_raw_handle())) };
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::Acquire)
    }

    pub(crate) fn pool_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.inner.cancelled)
    }
}

#[derive(Clone)]
pub struct WorkerSpec {
    pub operation: WorkerOperation,
    pub executable: PathBuf,
    pub input: PathBuf,
    pub output: PathBuf,
    /// Original EPUB file stem; the copied worker input is always `source.epub`.
    pub source_stem: Option<OsString>,
    pub work_dir: PathBuf,
    pub user_data_dir: PathBuf,
    pub timeout_secs: u32,
    pub environment: Vec<(OsString, OsString)>,
    #[cfg(test)]
    pub native_test_args: Option<Vec<OsString>>,
}

#[derive(Clone)]
pub enum WorkerOperation {
    Inspect,
    Cover,
    Convert { report: PathBuf },
}

impl WorkerSpec {
    /// Derived from the operation so native and fake spawners share one policy.
    pub fn process_memory_limit(&self) -> Option<usize> {
        match &self.operation {
            WorkerOperation::Cover => Some(COVER_PROCESS_MEMORY_LIMIT),
            WorkerOperation::Inspect | WorkerOperation::Convert { .. } => None,
        }
    }
}

#[cfg(any(windows, test))]
fn worker_arguments(spec: &WorkerSpec) -> Vec<OsString> {
    let mut args = match &spec.operation {
        WorkerOperation::Inspect | WorkerOperation::Cover => vec![
            spec.executable.as_os_str().to_os_string(),
            OsString::from(if matches!(&spec.operation, WorkerOperation::Cover) {
                "cover"
            } else {
                "inspect"
            }),
            spec.input.as_os_str().to_os_string(),
        ],
        WorkerOperation::Convert { report } => vec![
            spec.executable.as_os_str().to_os_string(),
            OsString::from("convert"),
            spec.input.as_os_str().to_os_string(),
            spec.output.as_os_str().to_os_string(),
            OsString::from("--work-dir"),
            spec.work_dir.as_os_str().to_os_string(),
            OsString::from("--user-data-dir"),
            spec.user_data_dir.as_os_str().to_os_string(),
            OsString::from("--report"),
            report.as_os_str().to_os_string(),
            OsString::from("--progress-json"),
            OsString::from("--timeout-secs"),
            OsString::from(spec.timeout_secs.to_string()),
        ],
    };
    if let WorkerOperation::Convert { .. } = &spec.operation {
        if let Some(stem) = &spec.source_stem {
            args.push(OsString::from("--source-stem"));
            args.push(stem.clone());
        }
    }
    args
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpubInspectSummary {
    pub layout: String,
    pub direction: String,
    pub spine_count: usize,
    pub sibling_pdf_exists: bool,
}

fn worker_environment() -> Vec<(OsString, OsString)> {
    filter_worker_environment(std::env::vars_os())
}

fn filter_worker_environment(
    pairs: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    pairs
        .into_iter()
        .filter(|(key, _)| {
            !key.to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("WEBVIEW2_")
        })
        .collect()
}

pub trait WorkerChild: Send {
    fn take_stdout(&mut self) -> io::Result<Box<dyn Read + Send>>;
    fn take_stderr(&mut self) -> io::Result<Box<dyn Read + Send>>;
    fn wait(&mut self, cancel: &CancelToken, timeout: Duration) -> Result<i32, EpubConvertError>;
    /// An elapsed slice leaves the process and its Job alive. Cancellation kills
    /// the Job before returning `Cancelled`, as with `wait`.
    fn wait_slice(
        &mut self,
        cancel: &CancelToken,
        slice: Duration,
    ) -> Result<SliceWait, EpubConvertError>;
    fn kill(&mut self) -> io::Result<()>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum SliceWait {
    Exited(i32),
    Cancelled,
    Elapsed,
}

pub trait WorkerSpawner: Send + Sync {
    fn spawn(&self, spec: &WorkerSpec) -> Result<Box<dyn WorkerChild>, EpubConvertError>;
}

pub struct NativeSpawner;

impl WorkerSpawner for NativeSpawner {
    fn spawn(&self, spec: &WorkerSpec) -> Result<Box<dyn WorkerChild>, EpubConvertError> {
        #[cfg(windows)]
        {
            windows_spawn(spec)
        }
        #[cfg(not(windows))]
        {
            let _ = spec;
            Err(EpubConvertError::Io(io::Error::new(
                io::ErrorKind::Unsupported,
                "Windows only",
            )))
        }
    }
}

pub fn worker_executable() -> io::Result<PathBuf> {
    if let Some(path) = std::env::var_os("MIV_EPUB_PDF_WORKER") {
        return Ok(PathBuf::from(path));
    }
    Ok(std::env::current_exe()?.with_file_name("mimageviewer-epub-pdf.exe"))
}

/// Inspect is a separate, cancellable worker process and must run off the UI thread.
pub fn inspect(
    source: &Path,
    cancel: &CancelToken,
    timeout_secs: u32,
) -> Result<EpubInspectSummary, EpubConvertError> {
    inspect_at(source, cancel, timeout_secs, &NativeSpawner)
}

pub fn inspect_at<S: WorkerSpawner>(
    source: &Path,
    cancel: &CancelToken,
    timeout_secs: u32,
    spawner: &S,
) -> Result<EpubInspectSummary, EpubConvertError> {
    let spec = WorkerSpec {
        operation: WorkerOperation::Inspect,
        executable: worker_executable()?,
        input: source.to_owned(),
        output: PathBuf::new(),
        source_stem: None,
        work_dir: PathBuf::new(),
        user_data_dir: PathBuf::new(),
        timeout_secs,
        environment: worker_environment(),
        #[cfg(test)]
        native_test_args: None,
    };
    let mut child = spawner.spawn(&spec)?;
    let stdout = child.take_stdout()?;
    let stderr = child.take_stderr()?;
    let output_thread = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        BufReader::new(stdout)
            .take(32 * 1024 * 1024)
            .read_to_end(&mut bytes)?;
        Ok::<_, io::Error>(bytes)
    });
    let stderr_thread = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = BufReader::new(stderr)
            .take(64 * 1024)
            .read_to_end(&mut bytes);
    });
    let waited = child.wait(cancel, Duration::from_secs(timeout_secs as u64));
    drop(child);
    let output = output_thread
        .join()
        .map_err(|_| EpubConvertError::Protocol)??;
    let _ = stderr_thread.join();
    let code = waited?;
    if cancel.is_cancelled() {
        return Err(EpubConvertError::Cancelled);
    }
    match code {
        2 => return Err(EpubConvertError::Drm),
        3 => return Err(EpubConvertError::Invalid),
        0 => {}
        _ => return Err(EpubConvertError::RenderFailed),
    }
    #[derive(Deserialize)]
    struct Inspected {
        rendition: InspectedRendition,
        direction: String,
        spine: Vec<InspectedSpine>,
        drm: String,
    }
    #[derive(Deserialize)]
    struct InspectedRendition {
        layout: Option<String>,
    }
    #[derive(Deserialize)]
    struct InspectedSpine {
        rendition: InspectedRendition,
    }
    let inspected: Inspected =
        serde_json::from_slice(&output).map_err(|_| EpubConvertError::Protocol)?;
    if inspected.drm != "none" {
        return Err(EpubConvertError::Drm);
    }
    let package_fixed = inspected.rendition.layout.as_deref() == Some("pre-paginated");
    let fixed_count = inspected
        .spine
        .iter()
        .filter(|item| {
            item.rendition.layout.as_deref() == Some("pre-paginated")
                || (package_fixed && item.rendition.layout.is_none())
        })
        .count();
    let layout = if fixed_count == 0 {
        "reflow"
    } else if fixed_count == inspected.spine.len() {
        "fixed"
    } else {
        "mixed"
    };
    Ok(EpubInspectSummary {
        layout: layout.to_owned(),
        direction: inspected.direction,
        spine_count: inspected.spine.len(),
        sibling_pdf_exists: source.with_extension("pdf").exists(),
    })
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EpubCoverRule {
    CoverImage,
    MetaCover,
    FirstPage,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EpubCoverAbsence {
    NoCandidate,
    Drm,
    Invalid,
    TooLarge,
    TooManyEntries,
}

#[derive(Debug, PartialEq, Eq)]
pub struct EpubCover {
    pub rule: EpubCoverRule,
    pub member: String,
    pub media_type: String,
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum EpubCoverResult {
    Found(EpubCover),
    None(EpubCoverAbsence),
}

const COVER_RESPONSE_LIMIT: u64 = 32 * 1024 * 1024;
const COVER_IMAGE_LIMIT: usize = 16 * 1024 * 1024;
const COVER_PROCESS_MEMORY_LIMIT: usize = 512 * 1024 * 1024;
const COVER_WAIT_SLICE: Duration = Duration::from_millis(100);

/// Runs only on a worker thread. `should_cancel` includes visibility cancellation,
/// which has no native event and must be checked between non-destructive waits.
pub fn extract_cover_at(
    source: &Path,
    should_cancel: impl Fn() -> bool,
    timeout: Duration,
) -> Result<EpubCoverResult, EpubConvertError> {
    extract_cover_with_spawner(source, should_cancel, timeout, &NativeSpawner)
}

fn extract_cover_with_spawner<S: WorkerSpawner>(
    source: &Path,
    should_cancel: impl Fn() -> bool,
    timeout: Duration,
    spawner: &S,
) -> Result<EpubCoverResult, EpubConvertError> {
    let started = Instant::now();
    let result = (|| {
        if should_cancel() {
            return Err(EpubConvertError::Cancelled);
        }
        if timeout.is_zero() {
            return Err(EpubConvertError::Timeout);
        }
        let cancel = CancelToken::new()?;
        let spec = WorkerSpec {
            operation: WorkerOperation::Cover,
            executable: worker_executable()?,
            input: source.to_owned(),
            output: PathBuf::new(),
            source_stem: None,
            work_dir: PathBuf::new(),
            user_data_dir: PathBuf::new(),
            timeout_secs: timeout.as_secs().min(u32::MAX as u64) as u32,
            environment: worker_environment(),
            #[cfg(test)]
            native_test_args: None,
        };
        // Preparing the environment can take time; do not launch an obsolete request.
        if should_cancel() {
            return Err(EpubConvertError::Cancelled);
        }
        let mut child = spawner.spawn(&spec)?;
        let stdout = child.take_stdout()?;
        let stderr = child.take_stderr()?;
        let output_thread = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            BufReader::new(stdout)
                .take(COVER_RESPONSE_LIMIT + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 > COVER_RESPONSE_LIMIT {
                return Err(EpubConvertError::Protocol);
            }
            Ok::<_, EpubConvertError>(bytes)
        });
        let stderr_thread = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = BufReader::new(stderr)
                .take(64 * 1024)
                .read_to_end(&mut bytes);
        });
        let waited = (|| loop {
            if should_cancel() {
                let _ = child.kill();
                return Err(EpubConvertError::Cancelled);
            }
            let remaining = timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                let _ = child.kill();
                return Err(EpubConvertError::Timeout);
            }
            match child.wait_slice(&cancel, remaining.min(COVER_WAIT_SLICE))? {
                SliceWait::Exited(code) => return Ok(code),
                SliceWait::Cancelled => return Err(EpubConvertError::Cancelled),
                SliceWait::Elapsed => {}
            }
        })();
        // Job ownership also closes descendants before joining pipe readers.
        drop(child);
        let output = output_thread.join().map_err(|_| EpubConvertError::Protocol);
        let _ = stderr_thread.join();
        let code = waited?;
        if should_cancel() {
            return Err(EpubConvertError::Cancelled);
        }
        if code != 0 {
            return Err(EpubConvertError::RenderFailed);
        }
        parse_cover_response(&output??)
    })();
    let (outcome, bytes) = match &result {
        Ok(EpubCoverResult::Found(cover)) => (format!("found/{:?}", cover.rule), cover.bytes.len()),
        Ok(EpubCoverResult::None(reason)) => (format!("none/{reason:?}"), 0),
        Err(EpubConvertError::Cancelled) => ("cancelled".into(), 0),
        Err(EpubConvertError::Timeout) => ("timeout".into(), 0),
        Err(EpubConvertError::Protocol) => ("protocol".into(), 0),
        Err(EpubConvertError::RenderFailed) => ("worker_exit".into(), 0),
        Err(_) => ("io".into(), 0),
    };
    crate::perf::event(
        "epub_cover",
        "extract",
        None,
        0,
        &[
            (
                "ms",
                serde_json::json!(started.elapsed().as_secs_f64() * 1000.0),
            ),
            ("result", serde_json::json!(outcome)),
            ("bytes", serde_json::json!(bytes)),
        ],
    );
    result
}

fn parse_cover_response(output: &[u8]) -> Result<EpubCoverResult, EpubConvertError> {
    #[derive(Deserialize)]
    #[serde(tag = "status", rename_all = "snake_case")]
    enum Response {
        Found {
            rule: EpubCoverRule,
            member: String,
            media_type: String,
            width: u32,
            height: u32,
            bytes_base64: String,
        },
        None {
            reason: EpubCoverAbsence,
        },
    }
    let response = serde_json::from_slice(output).map_err(|_| EpubConvertError::Protocol)?;
    match response {
        Response::None { reason } => Ok(EpubCoverResult::None(reason)),
        Response::Found {
            rule,
            member,
            media_type,
            width,
            height,
            bytes_base64,
        } => {
            // Bound the decoded allocation independently of the JSON receive cap.
            if bytes_base64.len() > COVER_IMAGE_LIMIT.div_ceil(3) * 4 {
                return Err(EpubConvertError::Protocol);
            }
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(bytes_base64)
                .map_err(|_| EpubConvertError::Protocol)?;
            if bytes.len() > COVER_IMAGE_LIMIT || bytes.is_empty() || width == 0 || height == 0 {
                return Err(EpubConvertError::Protocol);
            }
            Ok(EpubCoverResult::Found(EpubCover {
                rule,
                member,
                media_type,
                width,
                height,
                bytes,
            }))
        }
    }
}

pub fn convert(
    gate: &epub_cache::AliveGuard,
    source: &Path,
    cancel: &CancelToken,
    progress: &mpsc::Sender<ConvertProgress>,
    timeout_secs: u32,
    verifier: &dyn ConvertedPdfVerifier,
) -> ConvertResult {
    let data_dir = crate::data_dir::get();
    convert_at(
        ConvertContext {
            gate,
            data_dir: &data_dir,
            temp_root: &crate::materializer::epub_temp_root(),
        },
        source,
        cancel,
        progress,
        timeout_secs,
        &NativeSpawner,
        verifier,
    )
}

pub struct ConvertContext<'a> {
    pub gate: &'a epub_cache::AliveGuard,
    pub data_dir: &'a Path,
    pub temp_root: &'a Path,
}

/// Call from a worker thread only. `spawner` allows deterministic fake workers.
pub fn convert_at<S: WorkerSpawner>(
    context: ConvertContext<'_>,
    source: &Path,
    cancel: &CancelToken,
    progress: &mpsc::Sender<ConvertProgress>,
    timeout_secs: u32,
    spawner: &S,
    verifier: &dyn ConvertedPdfVerifier,
) -> ConvertResult {
    if !context.gate.authorizes(context.data_dir) {
        return Err(EpubConvertError::Cache(
            epub_cache::CacheError::InvalidState("gate for a different data directory"),
        ));
    }
    let _book_read = crate::pdf_loader::acquire_epub_book_lease(source);
    let mut db = EpubCache::open_at(context.data_dir)?;
    if timeout_secs == 0 {
        return Err(EpubConvertError::Invalid);
    }
    let reserved = db.reserve_output(source)?;
    if cancel.is_cancelled() {
        return Err(EpubConvertError::Cancelled);
    }
    let temp = TempFolder::create(context.temp_root)?;
    let source_copy = temp.path.join("source.epub");
    let (state, head_hash, full_hash) = copy_source(source, &source_copy, cancel)?;
    if cancel.is_cancelled() {
        return Err(EpubConvertError::Cancelled);
    }
    let final_path = reserved.final_path();
    fs::create_dir_all(final_path.parent().ok_or(EpubConvertError::Protocol)?)?;
    let part = reserved.part_path();
    let _part_cleanup = PartCleanup(part.to_owned());
    let (pages, direction, profile) = run_worker_to_part(
        source_copy,
        part,
        source.file_stem().map(OsStr::to_os_string),
        &temp,
        cancel,
        progress,
        timeout_secs,
        spawner,
    )?;
    verifier.verify(&reserved, pages, cancel)?;
    if cancel.is_cancelled() {
        return Err(EpubConvertError::Cancelled);
    }
    promote_part(part, final_path)?;
    let candidate = GenerationRow {
        generation_id: reserved.generation_id(),
        src_path_key: epub_cache::src_key(source),
        src_path: source.to_owned(),
        src_state: state,
        src_sha256: full_hash,
        src_head_hash: head_hash,
        pdf_file: final_path.to_owned(),
        pdf_size: fs::metadata(final_path)?.len(),
        page_count: pages as u32,
        direction,
        profile,
        created_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64,
        output_version: epub_cache::CONVERTER_OUTPUT_VERSION,
    };
    // Open before BEGIN IMMEDIATE. The guard denies writes until publish commits.
    let guard = WriteDenyingSource::open(source).map_err(map_source_open)?;
    db.publish(&candidate, &guard).map_err(Into::into)
}

fn run_worker_to_part<S: WorkerSpawner>(
    source_copy: PathBuf,
    part: &Path,
    source_stem: Option<OsString>,
    temp: &TempFolder,
    cancel: &CancelToken,
    progress: &mpsc::Sender<ConvertProgress>,
    timeout_secs: u32,
    spawner: &S,
) -> Result<(usize, String, String), EpubConvertError> {
    let spec = WorkerSpec {
        operation: WorkerOperation::Convert {
            report: temp.path.join("report.json"),
        },
        executable: worker_executable()?,
        input: source_copy,
        output: part.to_owned(),
        source_stem,
        work_dir: temp.path.join("work"),
        user_data_dir: temp.path.join("ud"),
        timeout_secs,
        environment: worker_environment(),
        #[cfg(test)]
        native_test_args: None,
    };
    let mut child = spawner.spawn(&spec)?;
    let stdout = child.take_stdout()?;
    let stderr = child.take_stderr()?;
    let progress_tx = progress.clone();
    let stdout_thread = std::thread::spawn(move || read_events(stdout, &progress_tx));
    let stderr_thread = std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines() {
            match line {
                Ok(line) => crate::logger::log(format!("epub_worker: {line}")),
                Err(_) => break,
            }
        }
    });
    let waited = child.wait(cancel, Duration::from_secs(timeout_secs as u64 + 10));
    drop(child); // Job handle closes on every exit path.
    let parsed = stdout_thread
        .join()
        .map_err(|_| EpubConvertError::Protocol)?;
    let _ = stderr_thread.join();
    let code = waited?;
    if cancel.is_cancelled() {
        return Err(EpubConvertError::Cancelled);
    }
    let result = parsed?;
    validate_result(code, result)
}

/// Explicit sibling-PDF save. Only the caller's worker thread may invoke this;
/// it performs filesystem, PDF-pool and SQLite operations.
pub fn save_sibling(
    gate: &epub_cache::AliveGuard,
    source: &Path,
    cancel: &CancelToken,
    progress: &mpsc::Sender<ConvertProgress>,
    timeout_secs: u32,
    verifier: &dyn ConvertedPdfVerifier,
) -> Result<SavedPdf, EpubConvertError> {
    let data_dir = crate::data_dir::get();
    save_sibling_at(
        ConvertContext {
            gate,
            data_dir: &data_dir,
            temp_root: &crate::materializer::epub_temp_root(),
        },
        source,
        cancel,
        progress,
        timeout_secs,
        &NativeSpawner,
        verifier,
    )
}

pub fn save_sibling_at<S: WorkerSpawner>(
    context: ConvertContext<'_>,
    source: &Path,
    cancel: &CancelToken,
    progress: &mpsc::Sender<ConvertProgress>,
    timeout_secs: u32,
    spawner: &S,
    verifier: &dyn ConvertedPdfVerifier,
) -> Result<SavedPdf, EpubConvertError> {
    if !context.gate.authorizes(context.data_dir) {
        return Err(
            epub_cache::CacheError::InvalidState("gate for a different data directory").into(),
        );
    }
    if timeout_secs == 0
        || !source
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
    {
        return Err(EpubConvertError::Invalid);
    }
    let destination = source.with_extension("pdf");
    if destination.exists() {
        return Err(EpubConvertError::ExistingPdf);
    }
    if cancel.is_cancelled() {
        return Err(EpubConvertError::Cancelled);
    }
    let _book_read = crate::pdf_loader::acquire_epub_book_lease(source);
    let mut cache = EpubCache::open_at(context.data_dir)?;
    let temp = TempFolder::create(&context.data_dir.join("epub_sibling_work"))?;
    let output = SiblingOutput {
        part_path: temp.path.join("finished.pdf"),
    };
    let source_guard = WriteDenyingSource::open(source).map_err(map_source_open)?;
    let source_state = source_guard.state()?;
    let cached = cache
        .current_generation(&epub_cache::src_key(source))?
        .filter(|row| {
            row.src_state == source_state
                && row.page_count > 0
                && row.output_version == epub_cache::CONVERTER_OUTPUT_VERSION
        })
        .filter(|row| cache.validate_generation_pdf(row).is_ok())
        .filter(|row| {
            fs::metadata(&row.pdf_file)
                .is_ok_and(|meta| meta.is_file() && meta.len() == row.pdf_size)
        });
    let (pages, reused_cache, expected_state, guard) = if let Some(row) = cached {
        copy_cached_pdf(&row.pdf_file, output.part_path(), cancel)?;
        (row.page_count as usize, true, source_state, source_guard)
    } else {
        drop(source_guard);
        let source_copy = temp.path.join("source.epub");
        let (state, _, _) = copy_source(source, &source_copy, cancel)?;
        let (pages, _, _) = run_worker_to_part(
            source_copy,
            output.part_path(),
            source.file_stem().map(OsStr::to_os_string),
            &temp,
            cancel,
            progress,
            timeout_secs,
            spawner,
        )?;
        let guard = WriteDenyingSource::open(source).map_err(map_source_open)?;
        (pages, false, state, guard)
    };
    // Hold the finished work file write-denied before PDFium verifies its path. The
    // copy below reads from this same handle, so verification and publication see
    // one immutable byte sequence.
    let mut verified_work_file = open_work_pdf_for_verification(output.part_path())?;
    verifier.verify_sibling(&output, pages, cancel)?;
    if cancel.is_cancelled() {
        return Err(EpubConvertError::Cancelled);
    }
    if guard.state()? != expected_state {
        return Err(EpubConvertError::SourceChanged);
    }
    let mut reserved = cache.reserve_sibling_output(&destination)?;
    let publish = (|| {
        let mut destination_file = match reserved.create_file() {
            Ok(file) => file,
            Err(error) => {
                if let Err(cleanup_error) = cache.abandon_sibling_reservation(&reserved) {
                    crate::logger::log(format!(
                        "epub sibling reservation removal failed: {cleanup_error:?}"
                    ));
                }
                return Err(EpubConvertError::Io(error));
            }
        };
        if let Err(error) = cache.mark_sibling_created(&mut reserved, &destination_file) {
            if let Err(cleanup_error) =
                epub_cache::discard_unrecorded_sibling_file(&destination_file, reserved.temp_path())
            {
                crate::logger::log(format!(
                    "epub sibling unrecorded temp removal failed: {cleanup_error:?}"
                ));
            }
            if let Err(cleanup_error) = cache.abandon_sibling_reservation(&reserved) {
                crate::logger::log(format!(
                    "epub sibling reservation removal failed: {cleanup_error:?}"
                ));
            }
            return Err(error.into());
        }
        let result = (|| {
            copy_verified_pdf_to_sibling_file(
                &mut verified_work_file,
                &mut destination_file,
                cancel,
            )?;
            if cancel.is_cancelled() {
                return Err(EpubConvertError::Cancelled);
            }
            if guard.state()? != expected_state {
                return Err(EpubConvertError::SourceChanged);
            }
            epub_cache::publish_sibling_file(&destination_file, reserved.temp_path(), &destination)
                .map_err(|error| {
                    if destination.exists() {
                        EpubConvertError::ExistingPdf
                    } else {
                        EpubConvertError::Io(error)
                    }
                })
        })();
        if result.is_err()
            && let Err(error) =
                epub_cache::discard_unrecorded_sibling_file(&destination_file, reserved.temp_path())
        {
            crate::logger::log(format!("epub sibling temp removal failed: {error:?}"));
        }
        drop(destination_file);
        result
    })();
    if reserved.was_created()
        && let Err(error) = cache.finish_sibling_output(&reserved)
    {
        crate::logger::log(format!(
            "epub sibling cleanup deferred to next startup: {error:?}"
        ));
    }
    publish?;
    drop(guard);
    Ok(copy_saved_pdf_metadata(
        context.data_dir,
        source,
        destination,
        reused_cache,
    ))
}

/// Shared by single/batch saves after publication and source guard release.
/// Cancellation remains immediate at the existing boundaries; this committed tail has no wait.
pub(crate) fn copy_saved_pdf_metadata(
    data_dir: &Path,
    source: &Path,
    destination: PathBuf,
    reused_cache: bool,
) -> SavedPdf {
    let mappings = [
        crate::rename_key_migration::StoreCopyPathMapping::exact(source, &destination),
        crate::rename_key_migration::StoreCopyPathMapping::virtual_prefix(source, &destination),
    ];
    let copied =
        crate::rename_key_migration::copy_restore_stores_without_identity_at(data_dir, &mappings);
    let presence = crate::content_identity::load_container_restore_presence(data_dir, &destination);
    let mut user_data_errors = copied.errors;
    if let Err(error) = &presence {
        let message = format!(
            "EPUB→PDF saved metadata readback {}: {error}",
            destination.display()
        );
        crate::logger::log(message.clone());
        user_data_errors.push(message);
    }
    let metadata = SavedPdfMetadata {
        destination_root: crate::path_key::normalize_keep_drive(&destination),
        presence,
        store_mutations: copied.store_mutations,
    };
    SavedPdf {
        path: destination,
        reused_cache,
        user_data_errors,
        metadata,
    }
}

pub(crate) fn log_saved_pdf_completion_not_received(path: &Path) {
    crate::logger::write(saved_pdf_completion_not_received_message(path));
}

pub(crate) fn saved_pdf_completion_not_received_message(
    path: &Path,
) -> mimageviewer_safe_log::SafeText {
    crate::safe_format!(
        "EPUB→PDF 保存後の設定の表示反映は次回起動時に行われます: {}",
        path.display()
    )
}

fn copy_cached_pdf(
    source: &Path,
    destination: &Path,
    cancel: &CancelToken,
) -> Result<(), EpubConvertError> {
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    copy_pdf_to_open_file(source, &mut output, cancel)
}

fn copy_pdf_to_open_file(
    source: &Path,
    output: &mut File,
    cancel: &CancelToken,
) -> Result<(), EpubConvertError> {
    let mut input = File::open(source)?;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        if cancel.is_cancelled() {
            return Err(EpubConvertError::Cancelled);
        }
        let read = input.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        output.write_all(&buffer[..read])?;
    }
    output.flush()?;
    Ok(())
}

fn open_work_pdf_for_verification(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        options.share_mode(0x0000_0001); // allow readers, deny writes and rename/delete
    }
    options.open(path)
}

/// The verified work PDF and the published bytes are checked through the retained temp handle.
fn copy_verified_pdf_to_sibling_file(
    input: &mut File,
    output: &mut File,
    cancel: &CancelToken,
) -> Result<(), EpubConvertError> {
    input.seek(SeekFrom::Start(0))?;
    let mut work_hash = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        if cancel.is_cancelled() {
            return Err(EpubConvertError::Cancelled);
        }
        let read = input.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        work_hash.update(&buffer[..read]);
        output.write_all(&buffer[..read])?;
    }
    output.flush()?;
    output.sync_all()?;
    output.seek(SeekFrom::Start(0))?;
    let mut destination_hash = Sha256::new();
    loop {
        if cancel.is_cancelled() {
            return Err(EpubConvertError::Cancelled);
        }
        let read = output.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        destination_hash.update(&buffer[..read]);
    }
    #[cfg(test)]
    if FAIL_NEXT_SIBLING_READBACK_HASH.with(|flag| flag.replace(false)) {
        destination_hash.update(b"injected mismatch");
    }
    if work_hash.finalize() != destination_hash.finalize() {
        return Err(EpubConvertError::InvalidPdf);
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    static FAIL_NEXT_SIBLING_READBACK_HASH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn copy_source(
    source: &Path,
    destination: &Path,
    cancel: &CancelToken,
) -> Result<(epub_cache::SourceState, String, String), EpubConvertError> {
    let mut source = WriteDenyingSource::open(source).map_err(map_source_open)?;
    let state = source.state()?;
    let mut copy = File::create(destination)?;
    let mut head_prefix = Vec::with_capacity(64 * 1024);
    let mut reader = CopyReader {
        source: source.file(),
        output: &mut copy,
        head_prefix: &mut head_prefix,
        cancel,
    };
    let full = match crate::content_identity::stage2_full_hash(&mut reader) {
        Ok(hash) => hash,
        Err(_) if cancel.is_cancelled() => return Err(EpubConvertError::Cancelled),
        Err(error) => return Err(error.into()),
    };
    let head =
        crate::content_identity::stage1_head_hash(&mut Cursor::new(head_prefix), state.size)?;
    copy.flush()?;
    if cancel.is_cancelled() {
        return Err(EpubConvertError::Cancelled);
    }
    if fs::metadata(destination)?.len() != state.size || source.state()? != state {
        return Err(EpubConvertError::SourceBusy);
    }
    Ok((state, head, full))
}

struct CopyReader<'a> {
    source: &'a mut File,
    output: &'a mut File,
    head_prefix: &'a mut Vec<u8>,
    cancel: &'a CancelToken,
}
impl Read for CopyReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        let read = self.source.read(buffer)?;
        self.output.write_all(&buffer[..read])?;
        let remaining = (64 * 1024usize).saturating_sub(self.head_prefix.len());
        self.head_prefix
            .extend_from_slice(&buffer[..read.min(remaining)]);
        Ok(read)
    }
}

fn map_source_open(error: io::Error) -> EpubConvertError {
    // Windows ERROR_SHARING_VIOLATION / ERROR_LOCK_VIOLATION.
    if matches!(error.raw_os_error(), Some(32 | 33)) {
        EpubConvertError::SourceBusy
    } else {
        EpubConvertError::Io(error)
    }
}

fn promote_part(part: &Path, final_path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt as _;
        use windows::Win32::Storage::FileSystem::MoveFileW;
        use windows::core::PCWSTR;
        let from: Vec<u16> = part.as_os_str().encode_wide().chain(Some(0)).collect();
        let to: Vec<u16> = final_path
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        // MoveFileW fails when the destination exists; no replacement flag is possible.
        unsafe { MoveFileW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr())) }
            .map_err(|error| io::Error::other(error.to_string()))
    }
    #[cfg(not(windows))]
    {
        fs::hard_link(part, final_path)?;
        fs::remove_file(part)
    }
}

struct TempFolder {
    path: PathBuf,
}
impl TempFolder {
    fn create(root: &Path) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        fs::create_dir_all(root)?;
        crate::materializer::validate_real_directory(root, "EPUB temp root")
            .map_err(io::Error::other)?;
        for _ in 0..100 {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = root.join(format!("epub-{}-{n}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "EPUB temp name exhaustion",
        ))
    }
}
impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = crate::materializer::remove_tree_without_following_links(&self.path);
    }
}
struct PartCleanup(PathBuf);
impl Drop for PartCleanup {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn read_events(
    stdout: Box<dyn Read + Send>,
    progress: &mpsc::Sender<ConvertProgress>,
) -> Result<WorkerEvent, EpubConvertError> {
    let mut final_result = None;
    for line in BufReader::new(stdout).lines() {
        let line = line?;
        let event: WorkerEvent =
            serde_json::from_str(&line).map_err(|_| EpubConvertError::Protocol)?;
        match event {
            WorkerEvent::Progress {
                phase,
                done,
                total,
                pages,
            } if final_result.is_none() => {
                let _ = progress.send(ConvertProgress {
                    phase,
                    done,
                    total,
                    pages,
                });
            }
            WorkerEvent::Result { .. } if final_result.is_none() => final_result = Some(event),
            _ => return Err(EpubConvertError::Protocol),
        }
    }
    final_result.ok_or(EpubConvertError::Protocol)
}

fn validate_result(
    code: i32,
    result: WorkerEvent,
) -> Result<(usize, String, String), EpubConvertError> {
    let WorkerEvent::Result {
        status,
        exit_code,
        page_count,
        direction,
        layout: _,
        profile,
        blocked_requests: _,
        message: _,
    } = result
    else {
        return Err(EpubConvertError::Protocol);
    };
    let expected = match status {
        Status::Success => 0,
        Status::Drm => 2,
        Status::Invalid => 3,
        Status::Webview2Missing => 4,
        Status::RenderFailed => 5,
        Status::Timeout => 6,
        Status::Webview2Unsupported => 8,
    };
    if code != exit_code || code != expected {
        return Err(EpubConvertError::Protocol);
    }
    match status {
        Status::Success => Ok((page_count, direction, profile)),
        Status::Drm => Err(EpubConvertError::Drm),
        Status::Invalid => Err(EpubConvertError::Invalid),
        Status::Webview2Missing => Err(EpubConvertError::WebView2Missing),
        Status::Webview2Unsupported => Err(EpubConvertError::WebView2Unsupported),
        Status::RenderFailed => Err(EpubConvertError::RenderFailed),
        Status::Timeout => Err(EpubConvertError::Timeout),
    }
}

/// Test-only placeholder. Production callers must supply PDFium verification.
#[cfg(test)]
fn verify_converted_pdf_stage2a(path: &Path, pages: usize) -> Result<(), EpubConvertError> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(EpubConvertError::InvalidPdf);
        }
        Err(error) => return Err(error.into()),
    };
    if pages == 0 || pages > u32::MAX as usize || !metadata.is_file() || metadata.len() == 0 {
        return Err(EpubConvertError::InvalidPdf);
    }
    let mut file = File::open(path)?;
    let mut header = [0; 5];
    file.read_exact(&mut header).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            EpubConvertError::InvalidPdf
        } else {
            EpubConvertError::Io(error)
        }
    })?;
    if &header != b"%PDF-" {
        return Err(EpubConvertError::InvalidPdf);
    }
    Ok(())
}

#[cfg(windows)]
mod windows_process {
    use super::*;
    use std::os::windows::io::AsRawHandle as _;
    use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::WaitForMultipleObjects;

    struct NativeChild(crate::job_process::JobChild);

    impl WorkerChild for NativeChild {
        fn take_stdout(&mut self) -> io::Result<Box<dyn Read + Send>> {
            Ok(Box::new(self.0.take_stdout()?))
        }
        fn take_stderr(&mut self) -> io::Result<Box<dyn Read + Send>> {
            Ok(Box::new(self.0.take_stderr()?))
        }
        fn wait(
            &mut self,
            cancel: &CancelToken,
            timeout: Duration,
        ) -> Result<i32, EpubConvertError> {
            match self.wait_slice(cancel, timeout)? {
                SliceWait::Exited(code) => Ok(code),
                SliceWait::Cancelled => Err(EpubConvertError::Cancelled),
                SliceWait::Elapsed => {
                    let _ = self.kill();
                    Err(EpubConvertError::Timeout)
                }
            }
        }
        fn kill(&mut self) -> io::Result<()> {
            self.0.kill_handle().kill()
        }
        fn wait_slice(
            &mut self,
            cancel: &CancelToken,
            slice: Duration,
        ) -> Result<SliceWait, EpubConvertError> {
            let handles = [
                HANDLE(self.0.process_handle().as_raw_handle()),
                HANDLE(cancel.inner.event.as_raw_handle()),
            ];
            let waited = unsafe {
                WaitForMultipleObjects(
                    &handles,
                    false,
                    slice.as_millis().min((u32::MAX - 1) as u128) as u32,
                )
            };
            if waited == WAIT_OBJECT_0 {
                return Ok(SliceWait::Exited(self.0.exit_code()?));
            }
            if waited.0 == WAIT_OBJECT_0.0 + 1 {
                let _ = self.kill();
                Ok(SliceWait::Cancelled)
            } else if waited == WAIT_TIMEOUT {
                Ok(SliceWait::Elapsed)
            } else {
                let _ = self.kill();
                Err(EpubConvertError::Io(io::Error::other(
                    "WaitForMultipleObjects failed",
                )))
            }
        }
    }
    pub(super) fn spawn(spec: &WorkerSpec) -> Result<Box<dyn WorkerChild>, EpubConvertError> {
        #[cfg(test)]
        if matches!(&spec.operation, WorkerOperation::Convert { .. })
            && spec.native_test_args.is_none()
        {
            crate::test_gpu_group::assert_gpu_test_group();
        }
        let args = worker_arguments(spec);
        #[cfg(test)]
        let args: Vec<OsString> = if let Some(test_args) = &spec.native_test_args {
            std::iter::once(args[0].clone())
                .chain(test_args.iter().cloned())
                .collect()
        } else {
            args
        };
        let child = crate::job_process::spawn_limited(
            &spec.executable,
            &args[1..],
            &spec.environment,
            crate::job_process::StdinMode::Null,
            crate::job_process::JobLimits {
                process_memory: spec.process_memory_limit(),
            },
        )?;
        Ok(Box::new(NativeChild(child)))
    }
}

#[cfg(windows)]
fn windows_spawn(spec: &WorkerSpec) -> Result<Box<dyn WorkerChild>, EpubConvertError> {
    windows_process::spawn(spec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn epub_convert_progress_parser_accepts_spine_pages_and_legacy_shape() {
        for (progress_json, expected_pages) in [
            (
                r#"{"event":"progress","phase":"print","done":2,"total":5,"pages":18}"#,
                Some(18),
            ),
            (
                r#"{"event":"progress","phase":"print","done":18,"total":0}"#,
                None,
            ),
        ] {
            let stream = format!(
                "{progress_json}\n{{\"event\":\"result\",\"status\":\"success\",\"exit_code\":0,\"page_count\":18,\"direction\":\"ltr\",\"layout\":\"reflow\",\"profile\":\"reflow-v1\",\"blocked_requests\":0,\"message\":\"\"}}\n"
            );
            let (tx, rx) = mpsc::channel();
            assert!(matches!(
                read_events(Box::new(Cursor::new(stream.into_bytes())), &tx).unwrap(),
                WorkerEvent::Result {
                    status: Status::Success,
                    ..
                }
            ));
            let progress = rx.recv().unwrap();
            assert_eq!(progress.phase, Phase::Print);
            assert_eq!(progress.pages, expected_pages);
            assert_eq!(progress.done, if expected_pages.is_some() { 2 } else { 18 });
            assert_eq!(progress.total, if expected_pages.is_some() { 5 } else { 0 });
        }
    }

    struct TestPdfVerifier;
    impl ConvertedPdfVerifier for TestPdfVerifier {
        fn verify(
            &self,
            output: &ReservedOutput,
            pages: usize,
            _cancel: &CancelToken,
        ) -> Result<(), EpubConvertError> {
            verify_converted_pdf_stage2a(output.part_path(), pages)
        }

        fn verify_sibling(
            &self,
            output: &SiblingOutput,
            pages: usize,
            _cancel: &CancelToken,
        ) -> Result<(), EpubConvertError> {
            verify_converted_pdf_stage2a(output.part_path(), pages)
        }
    }

    fn reserved_part(root: &Path) -> PathBuf {
        let conn = rusqlite::Connection::open(root.join("epub_cache.db")).unwrap();
        let file: String = conn
            .query_row(
                "SELECT pdf_file FROM generation_ids ORDER BY generation_id DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        PathBuf::from(file).with_extension("pdf.part")
    }

    #[derive(Clone, Copy)]
    enum FakeMode {
        Success,
        Failure(i32),
        NoResult,
        CrashAfterOutput,
        Cancel,
        Stale,
    }
    struct FakeSpawner {
        mode: FakeMode,
        source: PathBuf,
        killed: Arc<AtomicBool>,
    }
    struct FakeChild {
        stdout: Option<Vec<u8>>,
        code: i32,
        mode: FakeMode,
        killed: Arc<AtomicBool>,
    }
    impl WorkerSpawner for FakeSpawner {
        fn spawn(&self, spec: &WorkerSpec) -> Result<Box<dyn WorkerChild>, EpubConvertError> {
            assert_eq!(spec.process_memory_limit(), None);
            let WorkerOperation::Convert { report } = &spec.operation else {
                panic!("fake converter expected a convert request")
            };
            assert_eq!(spec.input.file_name().unwrap(), "source.epub");
            assert_eq!(spec.source_stem.as_deref(), self.source.file_stem());
            assert!(spec.work_dir.starts_with(spec.input.parent().unwrap()));
            assert!(spec.user_data_dir.starts_with(spec.input.parent().unwrap()));
            assert_eq!(report, &spec.input.parent().unwrap().join("report.json"));
            let args = worker_arguments(spec);
            assert!(args.windows(2).any(|pair| {
                pair[0] == OsStr::new("--report") && pair[1] == report.as_os_str()
            }));
            assert!(spec.environment.iter().all(|(name, _)| {
                !name
                    .to_string_lossy()
                    .to_ascii_uppercase()
                    .starts_with("WEBVIEW2_")
            }));
            if !matches!(self.mode, FakeMode::Failure(_) | FakeMode::NoResult) {
                fs::write(&spec.output, b"%PDF-1.4\nfake").unwrap();
            }
            // Match the real converter's report write. TempFolder owns this file.
            fs::write(report, b"{}").unwrap();
            if matches!(
                self.mode,
                FakeMode::Cancel | FakeMode::CrashAfterOutput | FakeMode::Failure(6)
            ) {
                fs::write(
                    format!("{}.tmp-worker", spec.output.display()),
                    b"worker residue",
                )
                .unwrap();
            }
            if matches!(self.mode, FakeMode::Stale) {
                fs::write(&self.source, b"changed source").unwrap();
            }
            let code = match self.mode {
                FakeMode::Failure(code) => code,
                FakeMode::CrashAfterOutput => 5,
                _ => 0,
            };
            let status = match code {
                0 => "success",
                2 => "drm",
                3 => "invalid",
                4 => "webview2_missing",
                5 => "render_failed",
                6 => "timeout",
                7 => "render_failed", // retired code: deliberately mismatches the status contract
                8 => "webview2_unsupported",
                _ => unreachable!(),
            };
            let stdout = if matches!(self.mode, FakeMode::NoResult | FakeMode::CrashAfterOutput) {
                Vec::new()
            } else {
                format!("{{\"event\":\"progress\",\"phase\":\"print\",\"done\":1,\"total\":0}}\n{{\"event\":\"result\",\"status\":\"{status}\",\"exit_code\":{code},\"page_count\":1,\"direction\":\"rtl\",\"layout\":\"reflow\",\"profile\":\"reflow-v1\",\"blocked_requests\":0,\"message\":\"\"}}\n").into_bytes()
            };
            Ok(Box::new(FakeChild {
                stdout: Some(stdout),
                code,
                mode: self.mode,
                killed: Arc::clone(&self.killed),
            }))
        }
    }
    impl WorkerChild for FakeChild {
        fn take_stdout(&mut self) -> io::Result<Box<dyn Read + Send>> {
            Ok(Box::new(Cursor::new(self.stdout.take().unwrap())))
        }
        fn take_stderr(&mut self) -> io::Result<Box<dyn Read + Send>> {
            Ok(Box::new(Cursor::new(Vec::<u8>::new())))
        }
        fn wait(
            &mut self,
            cancel: &CancelToken,
            _timeout: Duration,
        ) -> Result<i32, EpubConvertError> {
            if matches!(self.mode, FakeMode::Cancel) {
                cancel.cancel();
            }
            if cancel.is_cancelled() {
                self.killed.store(true, Ordering::Release);
                Err(EpubConvertError::Cancelled)
            } else {
                Ok(self.code)
            }
        }
        fn wait_slice(
            &mut self,
            cancel: &CancelToken,
            slice: Duration,
        ) -> Result<SliceWait, EpubConvertError> {
            match self.wait(cancel, slice) {
                Ok(code) => Ok(SliceWait::Exited(code)),
                Err(EpubConvertError::Cancelled) => Ok(SliceWait::Cancelled),
                Err(error) => Err(error),
            }
        }
        fn kill(&mut self) -> io::Result<()> {
            self.killed.store(true, Ordering::Release);
            Ok(())
        }
    }

    struct InspectSpawner {
        code: i32,
        stdout: Vec<u8>,
    }

    struct CoverSpawner {
        stdout: Vec<u8>,
        code: i32,
        slices: usize,
        killed: Arc<AtomicBool>,
        waits: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl CoverSpawner {
        fn new(stdout: Vec<u8>) -> Self {
            Self {
                stdout,
                code: 0,
                slices: 0,
                killed: Arc::new(AtomicBool::new(false)),
                waits: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            }
        }

        fn extract(&self) -> Result<EpubCoverResult, EpubConvertError> {
            extract_cover_with_spawner(
                Path::new("book.epub"),
                || false,
                Duration::from_secs(2),
                self,
            )
        }
    }

    impl WorkerSpawner for CoverSpawner {
        fn spawn(&self, spec: &WorkerSpec) -> Result<Box<dyn WorkerChild>, EpubConvertError> {
            assert!(matches!(&spec.operation, WorkerOperation::Cover));
            assert_eq!(spec.process_memory_limit(), Some(512 * 1024 * 1024));
            assert_eq!(
                worker_arguments(spec),
                vec![
                    spec.executable.clone().into_os_string(),
                    "cover".into(),
                    "book.epub".into()
                ]
            );
            assert!(spec.output.as_os_str().is_empty());
            assert!(spec.work_dir.as_os_str().is_empty());
            assert!(spec.user_data_dir.as_os_str().is_empty());
            assert!(spec.environment.iter().all(|(key, _)| {
                !key.to_string_lossy()
                    .to_ascii_uppercase()
                    .starts_with("WEBVIEW2_")
            }));
            Ok(Box::new(CoverChild {
                stdout: Some(self.stdout.clone()),
                code: self.code,
                remaining_slices: self.slices,
                killed: Arc::clone(&self.killed),
                waits: Arc::clone(&self.waits),
            }))
        }
    }

    struct CoverChild {
        stdout: Option<Vec<u8>>,
        code: i32,
        remaining_slices: usize,
        killed: Arc<AtomicBool>,
        waits: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl WorkerChild for CoverChild {
        fn take_stdout(&mut self) -> io::Result<Box<dyn Read + Send>> {
            Ok(Box::new(Cursor::new(self.stdout.take().unwrap())))
        }
        fn take_stderr(&mut self) -> io::Result<Box<dyn Read + Send>> {
            Ok(Box::new(Cursor::new(Vec::<u8>::new())))
        }
        fn wait(
            &mut self,
            cancel: &CancelToken,
            timeout: Duration,
        ) -> Result<i32, EpubConvertError> {
            match self.wait_slice(cancel, timeout)? {
                SliceWait::Exited(code) => Ok(code),
                SliceWait::Cancelled => Err(EpubConvertError::Cancelled),
                SliceWait::Elapsed => {
                    self.kill()?;
                    Err(EpubConvertError::Timeout)
                }
            }
        }
        fn wait_slice(
            &mut self,
            cancel: &CancelToken,
            slice: Duration,
        ) -> Result<SliceWait, EpubConvertError> {
            self.waits.fetch_add(1, Ordering::AcqRel);
            if cancel.is_cancelled() {
                self.kill()?;
                return Ok(SliceWait::Cancelled);
            }
            if self.remaining_slices > 0 {
                self.remaining_slices -= 1;
                std::thread::sleep(slice);
                Ok(SliceWait::Elapsed)
            } else {
                Ok(SliceWait::Exited(self.code))
            }
        }
        fn kill(&mut self) -> io::Result<()> {
            self.killed.store(true, Ordering::Release);
            Ok(())
        }
    }

    fn cover_found_json() -> Vec<u8> {
        br#"{"status":"found","rule":"cover_image","member":"OPS/cover.png","media_type":"image/png","width":640,"height":960,"bytes_base64":"aW1hZ2U="}"#.to_vec()
    }

    #[test]
    fn epub_extract_cover_found_decodes_payload_and_keeps_metadata() {
        let found = CoverSpawner::new(cover_found_json()).extract().unwrap();
        assert_eq!(
            found,
            EpubCoverResult::Found(EpubCover {
                rule: EpubCoverRule::CoverImage,
                member: "OPS/cover.png".into(),
                media_type: "image/png".into(),
                width: 640,
                height: 960,
                bytes: b"image".to_vec(),
            })
        );
    }

    #[test]
    fn epub_extract_cover_none_reasons_are_successful_typed_results() {
        for (reason, expected) in [
            ("no_candidate", EpubCoverAbsence::NoCandidate),
            ("drm", EpubCoverAbsence::Drm),
            ("invalid", EpubCoverAbsence::Invalid),
            ("too_large", EpubCoverAbsence::TooLarge),
            ("too_many_entries", EpubCoverAbsence::TooManyEntries),
        ] {
            let json = format!(r#"{{"status":"none","reason":"{reason}"}}"#);
            assert_eq!(
                CoverSpawner::new(json.into_bytes()).extract().unwrap(),
                EpubCoverResult::None(expected)
            );
        }
    }

    #[test]
    fn epub_extract_cover_nonzero_exit_is_transient_failure_even_for_none_json() {
        for code in [2, 3, 5, 6] {
            let mut fake = CoverSpawner::new(br#"{"status":"none","reason":"drm"}"#.to_vec());
            fake.code = code;
            assert!(matches!(
                fake.extract(),
                Err(EpubConvertError::RenderFailed)
            ));
        }
    }

    #[test]
    fn epub_extract_cover_invalid_json_and_unknown_results_are_protocol_errors() {
        for json in [
            "{",
            r#"{"status":"none","reason":"unknown"}"#,
            r#"{"status":"unknown"}"#,
        ] {
            assert!(matches!(
                CoverSpawner::new(json.as_bytes().to_vec()).extract(),
                Err(EpubConvertError::Protocol)
            ));
        }
    }

    #[test]
    fn epub_extract_cover_invalid_base64_is_protocol_error() {
        let json = String::from_utf8(cover_found_json())
            .unwrap()
            .replace("aW1hZ2U=", "!!bad!!");
        assert!(matches!(
            CoverSpawner::new(json.into_bytes()).extract(),
            Err(EpubConvertError::Protocol)
        ));
    }

    #[test]
    fn epub_extract_cover_receive_limit_rejects_even_valid_json_with_extra_whitespace() {
        let mut json = br#"{"status":"none","reason":"no_candidate"}"#.to_vec();
        json.resize(COVER_RESPONSE_LIMIT as usize + 1, b' ');
        assert!(matches!(
            CoverSpawner::new(json).extract(),
            Err(EpubConvertError::Protocol)
        ));
    }

    #[test]
    fn epub_extract_cover_decoded_payload_limit_is_independent_of_receive_limit() {
        let bytes =
            base64::engine::general_purpose::STANDARD.encode(vec![0u8; COVER_IMAGE_LIMIT + 1]);
        let json = String::from_utf8(cover_found_json())
            .unwrap()
            .replace("aW1hZ2U=", &bytes);
        assert!((json.len() as u64) < COVER_RESPONSE_LIMIT);
        assert!(matches!(
            CoverSpawner::new(json.into_bytes()).extract(),
            Err(EpubConvertError::Protocol)
        ));
    }

    #[test]
    fn epub_extract_cover_cancelled_before_launch_does_not_spawn() {
        assert!(matches!(
            extract_cover_with_spawner(
                Path::new("book.epub"),
                || true,
                Duration::from_secs(1),
                &NoSpawner
            ),
            Err(EpubConvertError::Cancelled)
        ));
    }

    #[test]
    fn epub_extract_cover_cancelled_after_setup_does_not_spawn() {
        let checks = std::cell::Cell::new(0);
        let result = extract_cover_with_spawner(
            Path::new("book.epub"),
            || {
                checks.set(checks.get() + 1);
                checks.get() > 1
            },
            Duration::from_secs(1),
            &NoSpawner,
        );
        assert!(matches!(result, Err(EpubConvertError::Cancelled)));
        assert_eq!(checks.get(), 2);
    }

    #[test]
    fn epub_extract_cover_visibility_cancel_during_wait_kills_child() {
        let mut fake = CoverSpawner::new(cover_found_json());
        fake.slices = 20;
        let result = extract_cover_with_spawner(
            Path::new("book.epub"),
            || fake.waits.load(Ordering::Acquire) > 0,
            Duration::from_secs(2),
            &fake,
        );
        assert!(matches!(result, Err(EpubConvertError::Cancelled)));
        assert!(fake.killed.load(Ordering::Acquire));
        assert_eq!(fake.waits.load(Ordering::Acquire), 1);
    }

    #[test]
    fn epub_extract_cover_more_than_one_slice_completes_without_kill() {
        let mut fake = CoverSpawner::new(cover_found_json());
        fake.slices = 2;
        let started = Instant::now();
        assert!(matches!(fake.extract(), Ok(EpubCoverResult::Found(_))));
        assert!(started.elapsed() >= Duration::from_millis(200));
        assert!(!fake.killed.load(Ordering::Acquire));
        assert_eq!(fake.waits.load(Ordering::Acquire), 3);
    }

    #[test]
    fn epub_extract_cover_overall_deadline_kills_child() {
        let mut fake = CoverSpawner::new(cover_found_json());
        fake.slices = 20;
        let result = extract_cover_with_spawner(
            Path::new("book.epub"),
            || false,
            Duration::from_millis(125),
            &fake,
        );
        assert!(matches!(result, Err(EpubConvertError::Timeout)));
        assert!(fake.killed.load(Ordering::Acquire));
    }

    #[test]
    fn epub_extract_cover_zero_deadline_does_not_spawn() {
        assert!(matches!(
            extract_cover_with_spawner(
                Path::new("book.epub"),
                || false,
                Duration::ZERO,
                &NoSpawner
            ),
            Err(EpubConvertError::Timeout)
        ));
    }

    #[test]
    fn epub_extract_cover_spawn_failure_is_transient_error() {
        struct FailingSpawner;
        impl WorkerSpawner for FailingSpawner {
            fn spawn(&self, _: &WorkerSpec) -> Result<Box<dyn WorkerChild>, EpubConvertError> {
                Err(io::Error::new(io::ErrorKind::NotFound, "missing worker").into())
            }
        }
        assert!(matches!(
            extract_cover_with_spawner(
                Path::new("book.epub"),
                || false,
                Duration::from_secs(1),
                &FailingSpawner
            ),
            Err(EpubConvertError::Io(_))
        ));
    }

    #[test]
    fn epub_fake_spawn_specs_limit_memory_only_for_cover() {
        // Each fake asserts the limit on the real request it receives. This
        // exercises request creation as well as the operation-derived policy.
        assert!(CoverSpawner::new(cover_found_json()).extract().is_ok());
        assert!(matches!(
            inspect_at(
                Path::new("book.epub"),
                &CancelToken::new().unwrap(),
                2,
                &InspectSpawner {
                    code: 2,
                    stdout: Vec::new()
                },
            ),
            Err(EpubConvertError::Drm)
        ));
        assert!(run(FakeMode::Success).0.is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn epub_extract_cover_native_memory_limit_excess_is_transient_failure() {
        struct MemoryHungryCover;
        impl WorkerSpawner for MemoryHungryCover {
            fn spawn(&self, spec: &WorkerSpec) -> Result<Box<dyn WorkerChild>, EpubConvertError> {
                assert!(matches!(&spec.operation, WorkerOperation::Cover));
                assert_eq!(spec.process_memory_limit(), Some(512 * 1024 * 1024));
                let mut spec = spec.clone();
                spec.executable = std::env::var_os("SystemRoot")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
                    .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
                // Allocation exceeds the Job's committed-memory limit. Windows
                // may terminate the child or reject allocation; allocation
                // failure is translated to a nonzero script exit for this test.
                // No product executable or real profile is used.
                spec.native_test_args = Some(vec![
                    "-NoProfile".into(), "-NonInteractive".into(), "-Command".into(),
                    "$ErrorActionPreference='Stop'; try { $bytes = [byte[]]::new(768 * 1024 * 1024); exit 0 } catch { exit 23 }".into(),
                ]);
                NativeSpawner.spawn(&spec)
            }
        }
        assert!(matches!(
            extract_cover_with_spawner(
                Path::new("book.epub"),
                || false,
                Duration::from_secs(10),
                &MemoryHungryCover,
            ),
            Err(EpubConvertError::RenderFailed)
        ));
    }

    #[cfg(windows)]
    fn native_sleeping_cover_child() -> Box<dyn WorkerChild> {
        let executable = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        NativeSpawner
            .spawn(&WorkerSpec {
                operation: WorkerOperation::Cover,
                executable,
                input: "book.epub".into(),
                output: PathBuf::new(),
                source_stem: None,
                work_dir: PathBuf::new(),
                user_data_dir: PathBuf::new(),
                timeout_secs: 1,
                environment: worker_environment(),
                native_test_args: Some(vec![
                    "-NoProfile".into(),
                    "-NonInteractive".into(),
                    "-Command".into(),
                    "Start-Sleep -Seconds 30".into(),
                ]),
            })
            .unwrap()
    }

    #[cfg(windows)]
    #[test]
    fn epub_extract_cover_native_slice_elapsed_preserves_child_and_legacy_wait_timeout_kills() {
        let mut child = native_sleeping_cover_child();
        let cancel = CancelToken::new().unwrap();
        assert_eq!(
            child
                .wait_slice(&cancel, Duration::from_millis(20))
                .unwrap(),
            SliceWait::Elapsed
        );
        assert_eq!(
            child
                .wait_slice(&cancel, Duration::from_millis(20))
                .unwrap(),
            SliceWait::Elapsed
        );
        assert!(matches!(
            child.wait(&cancel, Duration::from_millis(20)),
            Err(EpubConvertError::Timeout)
        ));
        assert!(matches!(
            child.wait_slice(&cancel, Duration::from_secs(3)).unwrap(),
            SliceWait::Exited(_)
        ));
    }

    #[cfg(windows)]
    #[test]
    fn epub_extract_cover_native_slice_cancel_terminates_job() {
        let mut child = native_sleeping_cover_child();
        let cancel = CancelToken::new().unwrap();
        cancel.cancel();
        assert_eq!(
            child.wait_slice(&cancel, Duration::from_secs(1)).unwrap(),
            SliceWait::Cancelled
        );
        let uncancelled = CancelToken::new().unwrap();
        assert!(matches!(
            child
                .wait_slice(&uncancelled, Duration::from_secs(3))
                .unwrap(),
            SliceWait::Exited(_)
        ));
    }

    #[cfg(windows)]
    #[test]
    fn epub_extract_cover_real_worker_round_trip_when_available() {
        // Same opt-in boundary as other native worker integration tests: do not
        // download or extract a worker. CI/dev supplies MIV_EPUB_PDF_WORKER.
        let worker = worker_executable().unwrap();
        if !worker.is_file() {
            eprintln!("skip-hint: EPUB PDF worker exe not found; set MIV_EPUB_PDF_WORKER");
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("cover.epub");
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(64, 128)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let png = png.into_inner();
        let mut archive = zip::ZipWriter::new(File::create(&source).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, bytes) in [
            ("mimetype", b"application/epub+zip".as_slice()),
            ("META-INF/container.xml", br#"<container><rootfiles><rootfile full-path="OPS/content.opf"/></rootfiles></container>"#.as_slice()),
            ("OPS/content.opf", br#"<package><metadata/><manifest><item id="cover" href="cover.png" media-type="image/png" properties="cover-image"/></manifest><spine><itemref idref="cover"/></spine></package>"#.as_slice()),
            ("OPS/cover.png", png.as_slice()),
        ] {
            archive.start_file(name, options).unwrap();
            archive.write_all(bytes).unwrap();
        }
        archive.finish().unwrap();
        let result = extract_cover_at(&source, || false, Duration::from_secs(10)).unwrap();
        let EpubCoverResult::Found(cover) = result else {
            panic!("expected found cover: {result:?}");
        };
        assert_eq!(cover.rule, EpubCoverRule::CoverImage);
        assert_eq!(cover.member, "OPS/cover.png");
        assert_eq!((cover.width, cover.height), (64, 128));
        assert_eq!(cover.bytes, png);
    }

    impl WorkerSpawner for InspectSpawner {
        fn spawn(&self, spec: &WorkerSpec) -> Result<Box<dyn WorkerChild>, EpubConvertError> {
            assert!(matches!(&spec.operation, WorkerOperation::Inspect));
            assert_eq!(spec.process_memory_limit(), None);
            assert!(
                !worker_arguments(spec)
                    .iter()
                    .any(|arg| arg == OsStr::new("--report"))
            );
            assert!(
                spec.input
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
            );
            Ok(Box::new(FakeChild {
                stdout: Some(self.stdout.clone()),
                code: self.code,
                mode: FakeMode::Success,
                killed: Arc::new(AtomicBool::new(false)),
            }))
        }
    }

    #[test]
    fn inspect_fake_worker_reports_summary_and_rejects_drm() {
        let spawner = InspectSpawner {
            code: 0,
            stdout: br#"{"rendition":{"layout":"pre-paginated"},"direction":"rtl","spine":[{"rendition":{"layout":null}},{"rendition":{"layout":null}}],"drm":"none"}"#.to_vec(),
        };
        let cancel = CancelToken::new().unwrap();
        assert_eq!(
            inspect_at(Path::new("book.epub"), &cancel, 5, &spawner).unwrap(),
            EpubInspectSummary {
                layout: "fixed".into(),
                direction: "rtl".into(),
                spine_count: 2,
                sibling_pdf_exists: false,
            }
        );
        let drm = InspectSpawner {
            code: 2,
            stdout: Vec::new(),
        };
        assert!(matches!(
            inspect_at(Path::new("book.epub"), &cancel, 5, &drm),
            Err(EpubConvertError::Drm)
        ));
    }

    #[test]
    fn inspect_worker_result_marks_existing_sibling_pdf() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("book.epub");
        fs::write(&source, b"epub").unwrap();
        fs::write(source.with_extension("pdf"), b"existing").unwrap();
        let spawner = InspectSpawner {
            code: 0,
            stdout: br#"{"rendition":{"layout":"pre-paginated"},"direction":"ltr","spine":[{"rendition":{"layout":null}}],"drm":"none"}"#.to_vec(),
        };
        let summary = inspect_at(&source, &CancelToken::new().unwrap(), 5, &spawner).unwrap();
        assert!(summary.sibling_pdf_exists);
    }

    fn run(mode: FakeMode) -> (ConvertResult, tempfile::TempDir, Arc<AtomicBool>, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("book.epub");
        fs::write(&source, b"source EPUB bytes").unwrap();
        let temp_root = tmp.path().join("temp");
        let killed = Arc::new(AtomicBool::new(false));
        let fake = FakeSpawner {
            mode,
            source: source.clone(),
            killed: Arc::clone(&killed),
        };
        let cancel = CancelToken::new().unwrap();
        let (tx, _rx) = mpsc::channel();
        let gate = epub_cache::startup_gate(tmp.path());
        let epub_cache::GateOutcome::Enabled { guard, .. } = gate else {
            panic!("test gate disabled");
        };
        let result = convert_at(
            ConvertContext {
                gate: &guard,
                data_dir: tmp.path(),
                temp_root: &temp_root,
            },
            &source,
            &cancel,
            &tx,
            3,
            &fake,
            &TestPdfVerifier,
        );
        (result, tmp, killed, temp_root)
    }

    struct NoSpawner;
    impl WorkerSpawner for NoSpawner {
        fn spawn(&self, _: &WorkerSpec) -> Result<Box<dyn WorkerChild>, EpubConvertError> {
            panic!("a current cache generation must be copied without launching the worker")
        }
    }

    fn save_with<S: WorkerSpawner>(
        root: &Path,
        source: &Path,
        spawner: &S,
        verifier: &dyn ConvertedPdfVerifier,
        cancel: &CancelToken,
    ) -> Result<SavedPdf, EpubConvertError> {
        let gate = epub_cache::startup_gate(root);
        let epub_cache::GateOutcome::Enabled { guard, .. } = gate else {
            panic!("test gate disabled")
        };
        let (tx, _rx) = mpsc::channel();
        save_sibling_at(
            ConvertContext {
                gate: &guard,
                data_dir: root,
                temp_root: &root.join("temp"),
            },
            source,
            cancel,
            &tx,
            3,
            spawner,
            verifier,
        )
    }

    #[test]
    fn sibling_save_reuses_current_generation_without_worker() {
        let (converted, tmp, _, _) = run(FakeMode::Success);
        assert!(converted.is_ok());
        let source = tmp.path().join("book.epub");
        let before = EpubCache::open_at(tmp.path())
            .unwrap()
            .list_current()
            .unwrap()
            .len();
        let saved = save_with(
            tmp.path(),
            &source,
            &NoSpawner,
            &TestPdfVerifier,
            &CancelToken::new().unwrap(),
        )
        .unwrap();
        assert!(saved.reused_cache);
        assert!(saved.path.exists());
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt as _;
            assert_eq!(
                fs::metadata(&saved.path).unwrap().file_attributes() & 0x2,
                0
            );
        }
        assert_eq!(
            EpubCache::open_at(tmp.path())
                .unwrap()
                .list_current()
                .unwrap()
                .len(),
            before
        );
    }

    #[test]
    fn sibling_save_reconverts_old_output_version_but_keeps_old_generation_viewable() {
        let (converted, tmp, _, _) = run(FakeMode::Success);
        assert!(converted.is_ok());
        let source = tmp.path().join("book.epub");
        let conn = rusqlite::Connection::open(tmp.path().join("epub_cache.db")).unwrap();
        conn.execute("UPDATE generations SET output_version=0", [])
            .unwrap();
        drop(conn);
        let old = EpubCache::open_at(tmp.path())
            .unwrap()
            .current_generation(&epub_cache::src_key(&source))
            .unwrap()
            .unwrap();
        assert_eq!(old.output_version, 0);
        assert!(old.pdf_file.exists());
        let fake = FakeSpawner {
            mode: FakeMode::Success,
            source: source.clone(),
            killed: Arc::new(AtomicBool::new(false)),
        };
        let saved = save_with(
            tmp.path(),
            &source,
            &fake,
            &TestPdfVerifier,
            &CancelToken::new().unwrap(),
        )
        .unwrap();
        assert!(!saved.reused_cache);
        assert!(saved.path.exists());
        assert_eq!(
            EpubCache::open_at(tmp.path())
                .unwrap()
                .current_generation(&epub_cache::src_key(&source))
                .unwrap()
                .unwrap()
                .generation_id,
            old.generation_id
        );
    }

    #[test]
    fn sibling_save_without_generation_converts_without_cache_row_and_cleans_part() {
        let tmp = tempfile::tempdir().unwrap();
        let library = tmp.path().join("library");
        fs::create_dir(&library).unwrap();
        let source = library.join("book.epub");
        fs::write(&source, b"source EPUB bytes").unwrap();
        let fake = FakeSpawner {
            mode: FakeMode::Success,
            source: source.clone(),
            killed: Arc::new(AtomicBool::new(false)),
        };
        let saved = save_with(
            tmp.path(),
            &source,
            &fake,
            &TestPdfVerifier,
            &CancelToken::new().unwrap(),
        )
        .unwrap();
        assert!(!saved.reused_cache);
        assert_eq!(fs::read(&saved.path).unwrap(), b"%PDF-1.4\nfake");
        let mut neighbors = fs::read_dir(&library)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>();
        neighbors.sort();
        assert_eq!(
            neighbors,
            vec![OsString::from("book.epub"), OsString::from("book.pdf")]
        );
        assert!(
            EpubCache::open_at(tmp.path())
                .unwrap()
                .list_current()
                .unwrap()
                .is_empty()
        );
        let conn = rusqlite::Connection::open(tmp.path().join("epub_cache.db")).unwrap();
        let outstanding: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM outstanding_sibling_outputs",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(outstanding, 0);
        assert_eq!(
            fs::read_dir(tmp.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().ends_with(".part"))
                .count(),
            0
        );
    }
    #[test]
    fn sibling_save_passes_original_stem_to_worker_after_copying_source() {
        struct WorkSpawner(FakeSpawner, PathBuf);
        impl WorkerSpawner for WorkSpawner {
            fn spawn(&self, spec: &WorkerSpec) -> Result<Box<dyn WorkerChild>, EpubConvertError> {
                assert!(spec.output.starts_with(self.1.join("epub_sibling_work")));
                self.0.spawn(spec)
            }
        }
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("MyNovel.epub");
        fs::write(&source, b"source EPUB bytes").unwrap();
        let fake = WorkSpawner(
            FakeSpawner {
                mode: FakeMode::Success,
                source: source.clone(),
                killed: Arc::new(AtomicBool::new(false)),
            },
            tmp.path().to_owned(),
        );
        let saved = save_with(
            tmp.path(),
            &source,
            &fake,
            &TestPdfVerifier,
            &CancelToken::new().unwrap(),
        )
        .unwrap();
        assert_eq!(saved.path, source.with_extension("pdf"));
        assert!(!saved.reused_cache);
    }

    #[test]
    fn sibling_save_stale_generation_runs_worker() {
        let (converted, tmp, _, _) = run(FakeMode::Success);
        assert!(converted.is_ok());
        let source = tmp.path().join("book.epub");
        fs::write(&source, b"new EPUB bytes").unwrap();
        let fake = FakeSpawner {
            mode: FakeMode::Success,
            source: source.clone(),
            killed: Arc::new(AtomicBool::new(false)),
        };
        let saved = save_with(
            tmp.path(),
            &source,
            &fake,
            &TestPdfVerifier,
            &CancelToken::new().unwrap(),
        )
        .unwrap();
        assert!(!saved.reused_cache);
        assert_eq!(
            EpubCache::open_at(tmp.path())
                .unwrap()
                .list_current()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn sibling_save_does_not_reuse_generation_path_outside_cache() {
        let (converted, tmp, _, _) = run(FakeMode::Success);
        assert!(converted.is_ok());
        let source = tmp.path().join("book.epub");
        let outside = tmp.path().join("outside.pdf");
        fs::write(&outside, b"%PDF-1.4\nfake").unwrap();
        let db = rusqlite::Connection::open(tmp.path().join("epub_cache.db")).unwrap();
        db.execute(
            "UPDATE generations SET pdf_file = ?1 WHERE src_path_key = ?2",
            rusqlite::params![outside.to_string_lossy(), epub_cache::src_key(&source)],
        )
        .unwrap();
        drop(db);
        let fake = FakeSpawner {
            mode: FakeMode::Success,
            source: source.clone(),
            killed: Arc::new(AtomicBool::new(false)),
        };
        let saved = save_with(
            tmp.path(),
            &source,
            &fake,
            &TestPdfVerifier,
            &CancelToken::new().unwrap(),
        )
        .unwrap();
        assert!(!saved.reused_cache);
    }

    struct PublishRaceVerifier {
        destination: PathBuf,
    }

    #[cfg(windows)]
    struct WorkFileLockVerifier;
    #[cfg(windows)]
    impl ConvertedPdfVerifier for WorkFileLockVerifier {
        fn verify(
            &self,
            _: &ReservedOutput,
            _: usize,
            _: &CancelToken,
        ) -> Result<(), EpubConvertError> {
            unreachable!()
        }
        fn verify_sibling(
            &self,
            output: &SiblingOutput,
            pages: usize,
            cancel: &CancelToken,
        ) -> Result<(), EpubConvertError> {
            assert!(
                OpenOptions::new()
                    .write(true)
                    .open(output.part_path())
                    .is_err()
            );
            TestPdfVerifier.verify_sibling(output, pages, cancel)
        }
    }

    #[cfg(windows)]
    #[test]
    fn sibling_save_holds_verified_work_file_write_denied_through_publish() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("book.epub");
        fs::write(&source, b"source EPUB bytes").unwrap();
        let fake = FakeSpawner {
            mode: FakeMode::Success,
            source: source.clone(),
            killed: Arc::new(AtomicBool::new(false)),
        };
        let saved = save_with(
            tmp.path(),
            &source,
            &fake,
            &WorkFileLockVerifier,
            &CancelToken::new().unwrap(),
        )
        .unwrap();
        assert_eq!(fs::read(saved.path).unwrap(), b"%PDF-1.4\nfake");
    }
    impl ConvertedPdfVerifier for PublishRaceVerifier {
        fn verify(
            &self,
            _: &ReservedOutput,
            _: usize,
            _: &CancelToken,
        ) -> Result<(), EpubConvertError> {
            unreachable!()
        }
        fn verify_sibling(
            &self,
            output: &SiblingOutput,
            pages: usize,
            cancel: &CancelToken,
        ) -> Result<(), EpubConvertError> {
            TestPdfVerifier.verify_sibling(output, pages, cancel)?;
            fs::write(&self.destination, b"another writer's PDF").unwrap();
            Ok(())
        }
    }

    #[test]
    fn sibling_save_publish_does_not_clobber_pdf_created_after_check() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("book.epub");
        fs::write(&source, b"source EPUB bytes").unwrap();
        let fake = FakeSpawner {
            mode: FakeMode::Success,
            source: source.clone(),
            killed: Arc::new(AtomicBool::new(false)),
        };
        let result = save_with(
            tmp.path(),
            &source,
            &fake,
            &PublishRaceVerifier {
                destination: source.with_extension("pdf"),
            },
            &CancelToken::new().unwrap(),
        );
        assert!(
            matches!(result, Err(EpubConvertError::ExistingPdf)),
            "{result:?}"
        );
        assert_eq!(
            fs::read(source.with_extension("pdf")).unwrap(),
            b"another writer's PDF"
        );
        assert_eq!(
            fs::read_dir(tmp.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().ends_with(".part"))
                .count(),
            0
        );
    }

    #[test]
    fn sibling_save_readback_hash_mismatch_removes_temp_without_publishing() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("book.epub");
        fs::write(&source, b"source EPUB bytes").unwrap();
        let fake = FakeSpawner {
            mode: FakeMode::Success,
            source: source.clone(),
            killed: Arc::new(AtomicBool::new(false)),
        };
        FAIL_NEXT_SIBLING_READBACK_HASH.with(|flag| flag.set(true));
        let result = save_with(
            tmp.path(),
            &source,
            &fake,
            &TestPdfVerifier,
            &CancelToken::new().unwrap(),
        );
        assert!(
            matches!(result, Err(EpubConvertError::InvalidPdf)),
            "{result:?}"
        );
        assert!(!source.with_extension("pdf").exists());
        assert_eq!(
            fs::read_dir(tmp.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().contains(".miv-part-"))
                .count(),
            0
        );
    }

    #[test]
    fn sibling_save_cancel_removes_part_and_does_not_publish() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("book.epub");
        fs::write(&source, b"source EPUB bytes").unwrap();
        let fake = FakeSpawner {
            mode: FakeMode::Cancel,
            source: source.clone(),
            killed: Arc::new(AtomicBool::new(false)),
        };
        let result = save_with(
            tmp.path(),
            &source,
            &fake,
            &TestPdfVerifier,
            &CancelToken::new().unwrap(),
        );
        assert!(
            matches!(result, Err(EpubConvertError::Cancelled)),
            "{result:?}"
        );
        assert!(!source.with_extension("pdf").exists());
        assert_eq!(
            fs::read_dir(tmp.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().ends_with(".part"))
                .count(),
            0
        );
    }

    #[test]
    fn sibling_save_cancel_timeout_and_worker_kill_leave_no_destination_temps() {
        for mode in [
            FakeMode::Cancel,
            FakeMode::Failure(6),
            FakeMode::CrashAfterOutput,
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let source = tmp.path().join("book.epub");
            fs::write(&source, b"source EPUB bytes").unwrap();
            let fake = FakeSpawner {
                mode,
                source: source.clone(),
                killed: Arc::new(AtomicBool::new(false)),
            };
            assert!(
                save_with(
                    tmp.path(),
                    &source,
                    &fake,
                    &TestPdfVerifier,
                    &CancelToken::new().unwrap()
                )
                .is_err()
            );
            assert!(!source.with_extension("pdf").exists());
            let leftovers: Vec<_> = fs::read_dir(tmp.path())
                .unwrap()
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| {
                    name.contains(".miv-part-")
                        || name.contains(".tmp-worker")
                        || name.ends_with(".part")
                })
                .collect();
            assert!(leftovers.is_empty(), "{leftovers:?}");
        }
    }

    #[test]
    fn sibling_save_worker_failure_removes_part_and_does_not_publish() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("book.epub");
        fs::write(&source, b"source EPUB bytes").unwrap();
        let fake = FakeSpawner {
            mode: FakeMode::Failure(5),
            source: source.clone(),
            killed: Arc::new(AtomicBool::new(false)),
        };
        let result = save_with(
            tmp.path(),
            &source,
            &fake,
            &TestPdfVerifier,
            &CancelToken::new().unwrap(),
        );
        assert!(
            matches!(result, Err(EpubConvertError::RenderFailed)),
            "{result:?}"
        );
        assert!(!source.with_extension("pdf").exists());
        assert_eq!(
            fs::read_dir(tmp.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().ends_with(".part"))
                .count(),
            0
        );
    }

    struct PermissionDeniedVerifier;
    impl ConvertedPdfVerifier for PermissionDeniedVerifier {
        fn verify(
            &self,
            _: &ReservedOutput,
            _: usize,
            _: &CancelToken,
        ) -> Result<(), EpubConvertError> {
            unreachable!()
        }

        fn verify_sibling(
            &self,
            _: &SiblingOutput,
            _: usize,
            _: &CancelToken,
        ) -> Result<(), EpubConvertError> {
            Err(EpubConvertError::Io(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "read-only destination",
            )))
        }
    }

    #[test]
    fn sibling_save_permission_failure_removes_part_and_does_not_publish() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("book.epub");
        fs::write(&source, b"source EPUB bytes").unwrap();
        let fake = FakeSpawner {
            mode: FakeMode::Success,
            source: source.clone(),
            killed: Arc::new(AtomicBool::new(false)),
        };
        let result = save_with(
            tmp.path(),
            &source,
            &fake,
            &PermissionDeniedVerifier,
            &CancelToken::new().unwrap(),
        );
        assert!(
            matches!(result, Err(EpubConvertError::Io(error)) if error.kind() == io::ErrorKind::PermissionDenied)
        );
        assert!(!source.with_extension("pdf").exists());
        assert_eq!(
            fs::read_dir(tmp.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().ends_with(".part"))
                .count(),
            0
        );
    }

    #[test]
    fn sibling_save_copies_existing_file_copy_data_but_not_identity_bookmarks_or_collection() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("book.epub");
        let destination = source.with_extension("pdf");
        fs::write(&source, b"source EPUB bytes").unwrap();
        let epub_key = crate::adjustment_db::normalize_path(&source);
        let pdf_key = crate::adjustment_db::normalize_path(&destination);
        let epub_page = format!("{epub_key}::page_1");
        let pdf_page = format!("{pdf_key}::page_1");
        let rating = crate::rating_db::RatingDb::open_at(tmp.path().join("rating.db")).unwrap();
        rating.set(&epub_key, 4).unwrap();
        drop(rating);
        let adjust =
            crate::adjustment_db::AdjustmentDb::open_at(&tmp.path().join("adjustment.db")).unwrap();
        let params = crate::adjustment::AdjustParams {
            brightness: 19.0,
            ..Default::default()
        };
        adjust.set_page_params(&epub_page, &params).unwrap();
        drop(adjust);
        let identity = rusqlite::Connection::open(tmp.path().join("content_identity.db")).unwrap();
        identity.execute_batch("CREATE TABLE edit_origin (file_key TEXT PRIMARY KEY, size INTEGER NOT NULL, head_hash TEXT NOT NULL, full_hash TEXT, hashed_mtime INTEGER NOT NULL, kind TEXT NOT NULL, last_edit_at INTEGER NOT NULL, has_restorable_content INTEGER NOT NULL)").unwrap();
        identity
            .execute(
                "INSERT INTO edit_origin VALUES (?1, 10, 'head', 'full', 20, 'epub', 30, 1)",
                [&epub_key],
            )
            .unwrap();
        drop(identity);
        let bookmarks_path = tmp.path().join("book_bookmarks.db");
        crate::book_bookmarks::ensure_schema_at(&bookmarks_path).unwrap();
        let bookmarks = rusqlite::Connection::open(&bookmarks_path).unwrap();
        bookmarks.execute("INSERT INTO book_bookmarks (container_key, container_path, container_kind, page_kind, page_value, page_key, created_at_ms) VALUES (?1, ?2, 'pdf', 'index', '1', 'page_1', 1)", rusqlite::params![crate::book_bookmarks::container_key(&source), source.to_string_lossy()]).unwrap();
        drop(bookmarks);
        let collection = rusqlite::Connection::open(tmp.path().join("collection.db")).unwrap();
        collection
            .execute_batch("CREATE TABLE collection_entries (source_path TEXT NOT NULL)")
            .unwrap();
        collection
            .execute(
                "INSERT INTO collection_entries VALUES (?1)",
                [source.to_string_lossy().as_ref()],
            )
            .unwrap();
        drop(collection);

        let fake = FakeSpawner {
            mode: FakeMode::Success,
            source: source.clone(),
            killed: Arc::new(AtomicBool::new(false)),
        };
        let saved = save_with(
            tmp.path(),
            &source,
            &fake,
            &TestPdfVerifier,
            &CancelToken::new().unwrap(),
        )
        .unwrap();
        assert!(
            saved.user_data_errors.is_empty(),
            "{:?}",
            saved.user_data_errors
        );
        let rating = crate::rating_db::RatingDb::open_at(tmp.path().join("rating.db")).unwrap();
        assert_eq!(rating.get(&epub_key), 4);
        assert_eq!(rating.get(&pdf_key), 4);
        let adjust =
            crate::adjustment_db::AdjustmentDb::open_at(&tmp.path().join("adjustment.db")).unwrap();
        assert_eq!(adjust.get_page_params(&epub_page).unwrap().brightness, 19.0);
        assert_eq!(adjust.get_page_params(&pdf_page).unwrap().brightness, 19.0);
        let identity = rusqlite::Connection::open(tmp.path().join("content_identity.db")).unwrap();
        let count: i64 = identity
            .query_row(
                "SELECT COUNT(*) FROM edit_origin WHERE file_key = ?1",
                [&pdf_key],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 0);
        let count: i64 = identity
            .query_row(
                "SELECT COUNT(*) FROM edit_origin WHERE file_key = ?1",
                [&epub_key],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
        let bookmarks = rusqlite::Connection::open(bookmarks_path).unwrap();
        let bookmark_paths: Vec<String> = bookmarks
            .prepare("SELECT container_path FROM book_bookmarks")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(bookmark_paths, vec![source.to_string_lossy().to_string()]);
        let collection = rusqlite::Connection::open(tmp.path().join("collection.db")).unwrap();
        let collection_paths: Vec<String> = collection
            .prepare("SELECT source_path FROM collection_entries")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(collection_paths, vec![source.to_string_lossy().to_string()]);
    }

    #[test]
    fn sibling_save_post_publish_bookkeeping_error_preserves_success_and_copies_data() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("book.epub");
        let destination = source.with_extension("pdf");
        fs::write(&source, b"source EPUB bytes").unwrap();
        let epub_key = crate::adjustment_db::normalize_path(&source);
        let pdf_key = crate::adjustment_db::normalize_path(&destination);
        crate::rating_db::RatingDb::open_at(tmp.path().join("rating.db"))
            .unwrap()
            .set(&epub_key, 4)
            .unwrap();
        let adjust =
            crate::adjustment_db::AdjustmentDb::open_at(&tmp.path().join("adjustment.db")).unwrap();
        adjust
            .set_page_params(
                &format!("{epub_key}::page_1"),
                &crate::adjustment::AdjustParams {
                    brightness: 19.0,
                    ..Default::default()
                },
            )
            .unwrap();
        drop(adjust);
        let fake = FakeSpawner {
            mode: FakeMode::Success,
            source: source.clone(),
            killed: Arc::new(AtomicBool::new(false)),
        };
        crate::epub_cache::fail_next_sibling_finish_for_test();
        let saved = save_with(
            tmp.path(),
            &source,
            &fake,
            &TestPdfVerifier,
            &CancelToken::new().unwrap(),
        )
        .unwrap();
        assert_eq!(saved.path, destination);
        assert!(
            saved.user_data_errors.is_empty(),
            "{:?}",
            saved.user_data_errors
        );
        assert!(saved.path.exists());
        let mut app = crate::app::setup_app_for_test();
        app.epub_convert = Some(
            crate::ui_dialogs::epub_convert::EpubConvertState::saved_for_test(
                source.clone(),
                crate::app::OpenRequestOwner::Navigation,
                saved,
                app.top_level_grid_view.generation(),
                app.smart_folder_transition_sequence,
                crate::app::StartupListIntent::ExplicitList,
            ),
        );
        let ctx = egui::Context::default();
        ctx.run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
            .drop_without_applying_deltas();
        assert_eq!(app.pdf_enumerate_pending.as_deref().unwrap().0, destination);
        assert_eq!(
            crate::rating_db::RatingDb::open_at(tmp.path().join("rating.db"))
                .unwrap()
                .get(&pdf_key),
            4
        );
        assert_eq!(
            crate::adjustment_db::AdjustmentDb::open_at(&tmp.path().join("adjustment.db"))
                .unwrap()
                .get_page_params(&format!("{pdf_key}::page_1"))
                .unwrap()
                .brightness,
            19.0
        );
        let db = crate::epub_cache::EpubCache::open_at(tmp.path()).unwrap();
        assert_eq!(db.outstanding_sibling_count_for_test(), 1);
        drop(db);
        assert!(matches!(
            crate::epub_cache::startup_gate(tmp.path()),
            crate::epub_cache::GateOutcome::Enabled { .. }
        ));
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            let db = crate::epub_cache::EpubCache::open_at(tmp.path()).unwrap();
            if db.outstanding_sibling_count_for_test() == 0 {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn epub_convert_fake_success_publishes_and_cleans_temp() {
        let (result, tmp, _, temp_root) = run(FakeMode::Success);
        assert!(matches!(result, Ok(PublishOutcome::Published)));
        let db = EpubCache::open_at(tmp.path()).unwrap();
        let row = db
            .current_generation(&epub_cache::src_key(&tmp.path().join("book.epub")))
            .unwrap()
            .unwrap();
        assert!(row.pdf_file.exists());
        assert_eq!(row.page_count, 1);
        let generation_files = fs::read_dir(row.pdf_file.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<Vec<_>>();
        assert_eq!(generation_files, vec![row.pdf_file.clone()]);
        assert!(fs::read_dir(temp_root).unwrap().next().is_none());
    }

    #[test]
    fn epub_convert_fake_maps_every_worker_error() {
        for (code, kind) in [
            (2, "drm"),
            (3, "invalid"),
            (4, "missing"),
            (5, "render"),
            (6, "timeout"),
            (8, "unsupported"),
        ] {
            let (result, _tmp, _, temp_root) = run(FakeMode::Failure(code));
            let matched = matches!(
                (&result, kind),
                (Err(EpubConvertError::Drm), "drm")
                    | (Err(EpubConvertError::Invalid), "invalid")
                    | (Err(EpubConvertError::WebView2Missing), "missing")
                    | (Err(EpubConvertError::RenderFailed), "render")
                    | (Err(EpubConvertError::Timeout), "timeout")
                    | (Err(EpubConvertError::WebView2Unsupported), "unsupported")
            );
            assert!(matched, "code {code}: {result:?}");
            assert!(fs::read_dir(temp_root).unwrap().next().is_none());
        }
    }

    #[test]
    fn epub_convert_fake_exit_seven_is_unexpected() {
        let (result, _tmp, _, temp_root) = run(FakeMode::Failure(7));
        assert!(
            matches!(result, Err(EpubConvertError::Protocol)),
            "{result:?}"
        );
        assert!(fs::read_dir(temp_root).unwrap().next().is_none());
    }

    #[test]
    fn epub_convert_fake_missing_result_or_crash_after_output_is_protocol_error() {
        for mode in [FakeMode::NoResult, FakeMode::CrashAfterOutput] {
            let (result, _, _, _) = run(mode);
            assert!(
                matches!(result, Err(EpubConvertError::Protocol)),
                "{result:?}"
            );
        }
    }

    #[test]
    fn epub_convert_rejects_result_exit_or_status_mismatch() {
        let result = WorkerEvent::Result {
            status: Status::Success,
            exit_code: 0,
            page_count: 1,
            direction: "rtl".into(),
            layout: "reflow".into(),
            profile: "reflow-v1".into(),
            blocked_requests: 0,
            message: String::new(),
        };
        assert!(matches!(
            validate_result(5, result),
            Err(EpubConvertError::Protocol)
        ));
        let result = WorkerEvent::Result {
            status: Status::Drm,
            exit_code: 0,
            page_count: 0,
            direction: "default".into(),
            layout: "unknown".into(),
            profile: "reflow-v1".into(),
            blocked_requests: 0,
            message: String::new(),
        };
        assert!(matches!(
            validate_result(0, result),
            Err(EpubConvertError::Protocol)
        ));
    }

    #[test]
    fn epub_convert_fake_cancel_kills_worker_and_cleans_part_and_temp() {
        let (result, tmp, killed, temp_root) = run(FakeMode::Cancel);
        assert!(matches!(result, Err(EpubConvertError::Cancelled)));
        assert!(killed.load(Ordering::Acquire));
        assert!(fs::read_dir(temp_root).unwrap().next().is_none());
        let db = EpubCache::open_at(tmp.path()).unwrap();
        assert!(db.list_current().unwrap().is_empty());
        assert!(!reserved_part(tmp.path()).exists());
    }

    #[test]
    fn epub_convert_fake_stale_after_copy_is_retired() {
        let (result, tmp, _, _) = run(FakeMode::Stale);
        assert!(matches!(result, Ok(PublishOutcome::Stale)), "{result:?}");
        let db = EpubCache::open_at(tmp.path()).unwrap();
        assert!(
            db.current_generation(&epub_cache::src_key(&tmp.path().join("book.epub")))
                .unwrap()
                .is_none()
        );
        assert_eq!(db.conn_for_tests_retired_count(), 1);
    }

    #[test]
    fn epub_convert_filters_all_webview2_environment_names() {
        let filtered = filter_worker_environment([
            (
                OsString::from("WEBVIEW2_USER_DATA_FOLDER"),
                OsString::from("bad"),
            ),
            (OsString::from("WebView2_Extra"), OsString::from("bad")),
            (OsString::from("PATH"), OsString::from("safe")),
        ]);
        assert_eq!(
            filtered,
            vec![(OsString::from("PATH"), OsString::from("safe"))]
        );
    }

    #[cfg(windows)]
    struct ScriptSpawner {
        script: PathBuf,
        mode: &'static str,
        started: std::sync::Mutex<Option<mpsc::Sender<()>>>,
    }

    #[cfg(windows)]
    struct ScriptChild(std::process::Child);

    #[cfg(windows)]
    impl WorkerSpawner for ScriptSpawner {
        fn spawn(&self, spec: &WorkerSpec) -> Result<Box<dyn WorkerChild>, EpubConvertError> {
            use std::os::windows::process::CommandExt as _;
            let powershell = std::env::var_os("SystemRoot")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
                .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
            let mut command = std::process::Command::new(powershell);
            command
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ])
                .arg(&self.script)
                .arg(&spec.output)
                .arg(self.mode)
                .env_clear()
                .envs(spec.environment.clone())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .creation_flags(0x0800_0000); // CREATE_NO_WINDOW
            let child = command.spawn()?;
            if let Some(tx) = self.started.lock().unwrap().take() {
                let _ = tx.send(());
            }
            Ok(Box::new(ScriptChild(child)))
        }
    }

    #[cfg(windows)]
    impl WorkerChild for ScriptChild {
        fn take_stdout(&mut self) -> io::Result<Box<dyn Read + Send>> {
            Ok(Box::new(
                self.0
                    .stdout
                    .take()
                    .ok_or_else(|| io::Error::other("stdout taken"))?,
            ))
        }
        fn take_stderr(&mut self) -> io::Result<Box<dyn Read + Send>> {
            Ok(Box::new(
                self.0
                    .stderr
                    .take()
                    .ok_or_else(|| io::Error::other("stderr taken"))?,
            ))
        }
        fn wait(
            &mut self,
            cancel: &CancelToken,
            timeout: Duration,
        ) -> Result<i32, EpubConvertError> {
            match self.wait_slice(cancel, timeout)? {
                SliceWait::Exited(code) => Ok(code),
                SliceWait::Cancelled => Err(EpubConvertError::Cancelled),
                SliceWait::Elapsed => {
                    let _ = self.kill();
                    Err(EpubConvertError::Timeout)
                }
            }
        }
        fn kill(&mut self) -> io::Result<()> {
            self.0.kill()?;
            self.0.wait()?;
            Ok(())
        }
        fn wait_slice(
            &mut self,
            cancel: &CancelToken,
            slice: Duration,
        ) -> Result<SliceWait, EpubConvertError> {
            use std::os::windows::io::AsRawHandle as _;
            use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
            use windows::Win32::System::Threading::WaitForMultipleObjects;
            let handles = [
                HANDLE(self.0.as_raw_handle()),
                HANDLE(cancel.inner.event.as_raw_handle()),
            ];
            let waited = unsafe {
                WaitForMultipleObjects(
                    &handles,
                    false,
                    slice.as_millis().min((u32::MAX - 1) as u128) as u32,
                )
            };
            if waited == WAIT_OBJECT_0 {
                return Ok(SliceWait::Exited(self.0.wait()?.code().unwrap_or(-1)));
            }
            if waited.0 == WAIT_OBJECT_0.0 + 1 {
                let _ = self.kill();
                Ok(SliceWait::Cancelled)
            } else if waited == WAIT_TIMEOUT {
                Ok(SliceWait::Elapsed)
            } else {
                let _ = self.kill();
                Err(EpubConvertError::Io(io::Error::other("fake wait failed")))
            }
        }
    }

    #[cfg(windows)]
    impl Drop for ScriptChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[cfg(windows)]
    fn script_spawner(
        root: &Path,
        mode: &'static str,
        started: Option<mpsc::Sender<()>>,
    ) -> ScriptSpawner {
        let script = root.join("fake-worker.ps1");
        fs::write(&script, r#"param([string]$outFile,[string]$mode)
if (Get-ChildItem Env:WEBVIEW2_* -ErrorAction SilentlyContinue) { exit 9 }
[System.IO.File]::WriteAllBytes($outFile, [System.Text.Encoding]::ASCII.GetBytes('%PDF-1.4 fake'))
Write-Output '{"event":"progress","phase":"print","done":1,"total":0}'
if ($mode -eq 'hang') { Start-Sleep -Seconds 30; exit 5 }
Write-Output '{"event":"result","status":"success","exit_code":0,"page_count":1,"direction":"rtl","layout":"reflow","profile":"reflow-v1","blocked_requests":0,"message":"env_clean"}'
exit 0
"#).unwrap();
        ScriptSpawner {
            script,
            mode,
            started: std::sync::Mutex::new(started),
        }
    }

    #[cfg(windows)]
    #[test]
    fn epub_convert_script_child_success_and_clean_environment() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("book.epub");
        fs::write(&src, b"epub bytes").unwrap();
        let spawner = script_spawner(tmp.path(), "success", None);
        let epub_cache::GateOutcome::Enabled { guard, .. } = epub_cache::startup_gate(tmp.path())
        else {
            panic!("gate disabled");
        };
        let (tx, rx) = mpsc::channel();
        let result = convert_at(
            ConvertContext {
                gate: &guard,
                data_dir: tmp.path(),
                temp_root: &tmp.path().join("temp"),
            },
            &src,
            &CancelToken::new().unwrap(),
            &tx,
            5,
            &spawner,
            &TestPdfVerifier,
        );
        assert!(
            matches!(result, Ok(PublishOutcome::Published)),
            "{result:?}"
        );
        assert_eq!(rx.try_recv().unwrap().phase, Phase::Print);
    }

    #[cfg(windows)]
    #[test]
    fn epub_convert_script_child_hang_cancel_kills_and_cleans() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("book.epub");
        fs::write(&src, b"epub bytes").unwrap();
        let (started_tx, started_rx) = mpsc::channel();
        let spawner = script_spawner(tmp.path(), "hang", Some(started_tx));
        let epub_cache::GateOutcome::Enabled { guard, .. } = epub_cache::startup_gate(tmp.path())
        else {
            panic!("gate disabled");
        };
        let cancel = CancelToken::new().unwrap();
        let cancel_on_start = cancel.clone();
        let signal = std::thread::spawn(move || {
            started_rx.recv().unwrap();
            cancel_on_start.cancel();
        });
        let (tx, _) = mpsc::channel();
        let result = convert_at(
            ConvertContext {
                gate: &guard,
                data_dir: tmp.path(),
                temp_root: &tmp.path().join("temp"),
            },
            &src,
            &cancel,
            &tx,
            5,
            &spawner,
            &TestPdfVerifier,
        );
        signal.join().unwrap();
        assert!(
            matches!(result, Err(EpubConvertError::Cancelled)),
            "{result:?}"
        );
        assert!(
            fs::read_dir(tmp.path().join("temp"))
                .unwrap()
                .next()
                .is_none()
        );
        let db = EpubCache::open_at(tmp.path()).unwrap();
        assert!(db.list_current().unwrap().is_empty());
        assert!(!reserved_part(tmp.path()).exists());
    }

    #[cfg(windows)]
    struct NativeScriptSpawner {
        script: PathBuf,
        mode: &'static str,
    }

    #[cfg(windows)]
    impl WorkerSpawner for NativeScriptSpawner {
        fn spawn(&self, spec: &WorkerSpec) -> Result<Box<dyn WorkerChild>, EpubConvertError> {
            let mut spec = spec.clone();
            spec.executable = std::env::var_os("SystemRoot")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
                .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
            spec.native_test_args = Some(vec![
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-ExecutionPolicy".into(),
                "Bypass".into(),
                "-File".into(),
                self.script.as_os_str().to_os_string(),
                spec.output.as_os_str().to_os_string(),
                self.mode.into(),
            ]);
            NativeSpawner.spawn(&spec)
        }
    }

    #[cfg(windows)]
    #[test]
    fn epub_convert_native_spawner_fake_child_success() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("book.epub");
        fs::write(&src, b"epub bytes").unwrap();
        let script = script_spawner(tmp.path(), "success", None).script;
        let spawner = NativeScriptSpawner {
            script,
            mode: "success",
        };
        let epub_cache::GateOutcome::Enabled { guard, .. } = epub_cache::startup_gate(tmp.path())
        else {
            panic!("gate disabled");
        };
        let (tx, rx) = mpsc::channel();
        let result = convert_at(
            ConvertContext {
                gate: &guard,
                data_dir: tmp.path(),
                temp_root: &tmp.path().join("temp"),
            },
            &src,
            &CancelToken::new().unwrap(),
            &tx,
            5,
            &spawner,
            &TestPdfVerifier,
        );
        assert!(
            matches!(result, Ok(PublishOutcome::Published)),
            "{result:?}"
        );
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap().phase,
            Phase::Print
        );
    }

    #[cfg(windows)]
    #[test]
    fn epub_convert_native_spawner_hang_after_progress_cancel_kills_job() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_owned();
        let src = root.join("book.epub");
        fs::write(&src, b"epub bytes").unwrap();
        let script = script_spawner(&root, "hang", None).script;
        let spawner = NativeScriptSpawner {
            script,
            mode: "hang",
        };
        let epub_cache::GateOutcome::Enabled { guard, .. } = epub_cache::startup_gate(&root) else {
            panic!("gate disabled");
        };
        let cancel = CancelToken::new().unwrap();
        let running_cancel = cancel.clone();
        let (tx, rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            convert_at(
                ConvertContext {
                    gate: &guard,
                    data_dir: &root,
                    temp_root: &root.join("temp"),
                },
                &src,
                &running_cancel,
                &tx,
                5,
                &spawner,
                &TestPdfVerifier,
            )
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(10)).unwrap().phase,
            Phase::Print
        );
        cancel.cancel();
        let result = handle.join().unwrap();
        assert!(
            matches!(result, Err(EpubConvertError::Cancelled)),
            "{result:?}"
        );
        assert!(
            fs::read_dir(tmp.path().join("temp"))
                .unwrap()
                .next()
                .is_none()
        );
        let db = EpubCache::open_at(tmp.path()).unwrap();
        assert!(db.list_current().unwrap().is_empty());
        assert!(!reserved_part(tmp.path()).exists());
    }

    #[cfg(windows)]
    #[test]
    fn epub_convert_native_spawner_timeout_cleans_part_and_temp() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("book.epub");
        fs::write(&src, b"epub bytes").unwrap();
        let script = script_spawner(tmp.path(), "hang", None).script;
        let spawner = NativeScriptSpawner {
            script,
            mode: "hang",
        };
        let epub_cache::GateOutcome::Enabled { guard, .. } = epub_cache::startup_gate(tmp.path())
        else {
            panic!("gate disabled");
        };
        let (tx, rx) = mpsc::channel();
        let result = convert_at(
            ConvertContext {
                gate: &guard,
                data_dir: tmp.path(),
                temp_root: &tmp.path().join("temp"),
            },
            &src,
            &CancelToken::new().unwrap(),
            &tx,
            1,
            &spawner,
            &TestPdfVerifier,
        );
        assert!(
            matches!(result, Err(EpubConvertError::Timeout)),
            "{result:?}"
        );
        assert_eq!(rx.try_recv().unwrap().phase, Phase::Print);
        assert!(!reserved_part(tmp.path()).exists());
        assert!(
            fs::read_dir(tmp.path().join("temp"))
                .unwrap()
                .next()
                .is_none()
        );
    }

    #[cfg(windows)]
    #[test]
    fn epub_convert_source_busy_with_open_writer() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("book.epub");
        fs::write(&source, b"epub").unwrap();
        let _writer = fs::OpenOptions::new()
            .write(true)
            .share_mode(0x0000_0001)
            .open(&source)
            .unwrap();
        let result = copy_source(
            &source,
            &tmp.path().join("copy.epub"),
            &CancelToken::new().unwrap(),
        );
        assert!(matches!(result, Err(EpubConvertError::SourceBusy)));
    }
}
