//! PDF ファイルの列挙・レンダリングモジュール。
//!
//! ## アーキテクチャ (マルチプロセス並列化)
//!
//! PDFium はスレッドセーフではない。pdfium-render の `thread_safe` feature は
//! 内部 Mutex で全操作を直列化するだけで性能向上なし。
//!
//! そこで、mImageViewer の exe 自体を `--pdf-worker` モードで起動する
//! ワーカープロセスプール (`PdfWorkerPool`) を実装。各ワーカーが独立に
//! PDFium を初期化し、真の並列レンダリングを実現する。
//!
//! ```text
//! [Main Process]
//!   ├── PdfWorkerPool (N 個のワーカープロセス)
//!   │     ├── Worker 0: mimageviewer.exe --pdf-worker
//!   │     ├── Worker 1: mimageviewer.exe --pdf-worker
//!   │     └── Worker 2: mimageviewer.exe --pdf-worker
//! ```
//!
//! 通信: stdin/stdout バイナリプロトコル (長さプレフィックス付き)。
//!
//! PDFium DLL は exe 内に埋め込まれており、初回アクセス時に
//! `%APPDATA%/mimageviewer/pdfium.dll` に展開される。

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};

use crate::epub_cache::{self, EpubCache, GateOutcome};

mod render_epoch;
pub use render_epoch::{PdfRenderEpochOwner, PdfRenderEpochTicket, PdfRenderValidity};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentStamp {
    /// `None` means this PDF path has not been statted by the caller yet.
    File {
        mtime: Option<std::time::SystemTime>,
        size: Option<u64>,
    },
    Generation {
        id: i64,
        pdf_size: u64,
    },
}

impl DocumentStamp {
    /// Existing catalog integer columns carry the generation identity for EPUB.
    /// The PDF branch keeps its existing caller-supplied file attributes.
    pub fn generation_catalog_pair(&self) -> Option<(i64, i64)> {
        match self {
            Self::Generation { id, pdf_size } => {
                i64::try_from(*pdf_size).ok().map(|size| (*id, size))
            }
            Self::File { .. } => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ReadTarget(ReadTargetKind);

#[derive(Debug, Clone)]
enum ReadTargetKind {
    File(ReadTargetData),
    Generation {
        data: ReadTargetData,
        // A published EPUB generation cannot leave the resolver without its read lease.
        _lease: Arc<EpubReadLease>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadTargetData {
    pub read_path: ResolvedReadPath,
    pub stamp: DocumentStamp,
    /// Original EPUB attributes for display, separate from the generation stamp.
    pub display_source_state: Option<epub_cache::SourceState>,
    /// Direction recorded for this immutable EPUB generation; PDFs have no value here.
    pub epub_direction: Option<PdfReadingDirection>,
}

impl PartialEq for ReadTarget {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for ReadTarget {}

impl std::ops::Deref for ReadTarget {
    type Target = ReadTargetData;

    fn deref(&self) -> &Self::Target {
        match &self.0 {
            ReadTargetKind::File(data) | ReadTargetKind::Generation { data, .. } => data,
        }
    }
}

impl ReadTargetData {
    fn with_read_lease(self, lease: EpubReadLease) -> ReadTarget {
        assert!(matches!(self.stamp, DocumentStamp::Generation { .. }));
        ReadTarget(ReadTargetKind::Generation {
            data: self,
            _lease: Arc::new(lease),
        })
    }
}

/// A worker path whose origin has passed the logical-path resolver, except for
/// the physical converter output admitted by `verify_converted_pdf`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ResolvedReadPath(PathBuf);

impl ResolvedReadPath {
    fn from_resolution(path: PathBuf) -> Self {
        Self(path)
    }

    fn physical_converter_output(output: &epub_cache::ReservedOutput) -> Self {
        Self(output.part_path().to_owned())
    }

    fn physical_sibling_output(output: &crate::epub_convert::SiblingOutput) -> Self {
        Self(output.part_path().to_owned())
    }

    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadPathClass {
    Passthrough,
    Epub,
}

fn classify_read_path(logical: &Path) -> ReadPathClass {
    if logical
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
    {
        ReadPathClass::Epub
    } else {
        ReadPathClass::Passthrough
    }
}

fn passthrough_read_target(logical: &Path) -> ReadTarget {
    ReadTarget(ReadTargetKind::File(ReadTargetData {
        read_path: ResolvedReadPath::from_resolution(logical.to_owned()),
        stamp: DocumentStamp::File {
            mtime: None,
            size: None,
        },
        display_source_state: None,
        epub_direction: None,
    }))
}

#[derive(Debug, Clone)]
pub enum PdfReadError {
    PasswordRequired,
    NotConverted,
    EpubUnavailable { reason: Arc<str> },
    Other(Arc<std::io::Error>),
}

impl PdfReadError {
    pub fn kind(&self) -> std::io::ErrorKind {
        match self {
            Self::PasswordRequired => std::io::ErrorKind::PermissionDenied,
            Self::NotConverted => std::io::ErrorKind::NotFound,
            Self::EpubUnavailable { .. } => std::io::ErrorKind::NotConnected,
            Self::Other(error) => error.kind(),
        }
    }

    fn into_io(self) -> std::io::Error {
        let kind = self.kind();
        std::io::Error::new(kind, self)
    }

    fn from_io(error: std::io::Error) -> Self {
        if let Some(typed) = error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<Self>())
        {
            return typed.clone();
        }
        if is_password_required_error(&error) {
            Self::PasswordRequired
        } else {
            Self::Other(Arc::new(error))
        }
    }
}

pub(crate) fn typed_read_error(error: &std::io::Error) -> Option<PdfReadError> {
    error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<PdfReadError>())
        .cloned()
}

impl fmt::Display for PdfReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PasswordRequired => write!(f, "PDF password required"),
            Self::NotConverted => write!(f, "EPUB has not been converted"),
            Self::EpubUnavailable { reason } => write!(f, "EPUB unavailable: {reason}"),
            Self::Other(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for PdfReadError {}

impl From<std::io::Error> for PdfReadError {
    fn from(error: std::io::Error) -> Self {
        Self::from_io(error)
    }
}

static EPUB_GATE: OnceLock<GateOutcome> = OnceLock::new();
static EPUB_PINNED: OnceLock<Mutex<HashMap<String, ReadTargetData>>> = OnceLock::new();
// A ledger writer and the first pin of the same logical book must have one
// linearization point. The map lock is only held while finding a book lock;
// SQLite and source I/O never block resolution of a different book.
static EPUB_PIN_GUARDS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
static EPUB_PIN_COORD: OnceLock<(Mutex<EpubPinCoordState>, Condvar)> = OnceLock::new();

#[derive(Default)]
struct EpubPinCoordState {
    active_books: HashMap<String, usize>,
    active_reads: HashMap<String, usize>,
    active_ranges: Vec<(u64, Vec<EpubKeyMatch>)>,
    active_deletions: HashSet<String>,
    next_range_id: u64,
}

fn epub_pin_coord() -> &'static (Mutex<EpubPinCoordState>, Condvar) {
    EPUB_PIN_COORD.get_or_init(|| (Mutex::new(EpubPinCoordState::default()), Condvar::new()))
}

#[derive(Clone, Debug)]
enum EpubKeyMatch {
    Exact(String),
    Prefix(String),
}

impl EpubKeyMatch {
    fn contains(&self, key: &str) -> bool {
        match self {
            Self::Exact(exact) => key == exact,
            Self::Prefix(prefix) => key.starts_with(prefix),
        }
    }

    fn overlaps(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Exact(a), Self::Exact(b)) => a == b,
            (Self::Exact(exact), Self::Prefix(prefix))
            | (Self::Prefix(prefix), Self::Exact(exact)) => exact.starts_with(prefix),
            (Self::Prefix(a), Self::Prefix(b)) => a.starts_with(b) || b.starts_with(a),
        }
    }
}

/// The exact normalized ledger keys a store operation may read or write.
/// SQL's `key/…` and `key::…` families are distinct from the exact key.
pub(crate) enum EpubPinCoverage {
    Exact(PathBuf),
    PathAndDescendants(PathBuf),
    VirtualDescendants(PathBuf),
}

impl EpubPinCoverage {
    fn append_matches(&self, result: &mut Vec<EpubKeyMatch>) {
        let (path, exact, slash, virtual_entries) = match self {
            Self::Exact(path) => (path, true, false, false),
            Self::PathAndDescendants(path) => (path, true, true, true),
            Self::VirtualDescendants(path) => (path, false, false, true),
        };
        let key = epub_cache::src_key(path);
        if key.is_empty() {
            return;
        }
        if exact {
            result.push(EpubKeyMatch::Exact(key.clone()));
        }
        if slash {
            result.push(EpubKeyMatch::Prefix(format!("{key}/")));
        }
        if virtual_entries {
            result.push(EpubKeyMatch::Prefix(format!("{key}::")));
        }
    }
}

fn ranges_overlap(a: &[EpubKeyMatch], b: &[EpubKeyMatch]) -> bool {
    a.iter()
        .any(|left| b.iter().any(|right| left.overlaps(right)))
}

pub(crate) struct EpubBookLease(String);

#[derive(Debug)]
pub(crate) struct EpubReadLease(String);

impl Drop for EpubReadLease {
    fn drop(&mut self) {
        let (mutex, changed) = epub_pin_coord();
        let wait = crate::perf::close_nav::Wait::for_close(
            crate::perf::close_nav::WaitSite::EpubPins,
            "read_lease_drop",
        );
        let mut state = mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        wait.acquired();
        let count = state
            .active_reads
            .get_mut(&self.0)
            .expect("read lease exists");
        *count -= 1;
        if *count == 0 {
            state.active_reads.remove(&self.0);
        }
        changed.notify_all();
    }
}

fn enter_epub_read(key: &str) -> EpubReadLease {
    let (mutex, changed) = epub_pin_coord();
    let mut state = mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    while state.active_deletions.contains(key) {
        state = changed
            .wait(state)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
    *state.active_reads.entry(key.to_owned()).or_default() += 1;
    EpubReadLease(key.to_owned())
}

fn try_enter_epub_read(key: &str) -> Option<EpubReadLease> {
    let wait = crate::perf::close_nav::Wait::for_close(
        crate::perf::close_nav::WaitSite::EpubPins,
        "try_enter_read",
    );
    let mut state = epub_pin_coord()
        .0
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    wait.acquired();
    if state.active_deletions.contains(key) {
        return None;
    }
    *state.active_reads.entry(key.to_owned()).or_default() += 1;
    Some(EpubReadLease(key.to_owned()))
}

/// UI ownership is acquired without filesystem work or waiting for a delete.
pub(crate) fn try_acquire_epub_read_lease(logical: &Path) -> Option<EpubReadLease> {
    try_enter_epub_read(&epub_cache::src_key(logical))
}

/// Background Remote requests may wait for an in-progress deletion before
/// resolving the book again. The lease then lives with the resolved address.
pub(crate) fn acquire_epub_read_lease(logical: &Path) -> EpubReadLease {
    enter_epub_read(&epub_cache::src_key(logical))
}

/// An accepted UI open owns the logical EPUB until it is adopted or cancelled.
/// Clones share one coordinator entry, so a transition can hand the path to its
/// successor without a gap in deletion protection. A non-EPUB path has no lease.
#[derive(Clone, Debug)]
pub(crate) struct LeasedEpubPath {
    path: PathBuf,
    _lease: Option<Arc<EpubReadLease>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EpubReadAdmissionRefusal {
    DeletionInProgress,
}

impl LeasedEpubPath {
    pub(crate) fn try_new(path: PathBuf) -> Result<Self, EpubReadAdmissionRefusal> {
        let lease = if is_epub(&path) {
            Some(Arc::new(
                try_acquire_epub_read_lease(&path)
                    .ok_or(EpubReadAdmissionRefusal::DeletionInProgress)?,
            ))
        } else {
            None
        };
        Ok(Self {
            path,
            _lease: lease,
        })
    }

    /// Only background workers may wait behind an in-progress exclusive deletion.
    pub(crate) fn acquire_on_worker(path: PathBuf) -> Self {
        let lease = is_epub(&path).then(|| Arc::new(acquire_epub_read_lease(&path)));
        Self {
            path,
            _lease: lease,
        }
    }

    pub(crate) fn has_epub_lease(&self) -> bool {
        self._lease.is_some()
    }
}

impl std::ops::Deref for LeasedEpubPath {
    type Target = PathBuf;

    fn deref(&self) -> &Self::Target {
        &self.path
    }
}

impl PartialEq for LeasedEpubPath {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
    }
}

impl Eq for LeasedEpubPath {}

impl PartialEq<PathBuf> for LeasedEpubPath {
    fn eq(&self, other: &PathBuf) -> bool {
        &self.path == other
    }
}

impl Drop for EpubBookLease {
    fn drop(&mut self) {
        let (mutex, changed) = epub_pin_coord();
        let mut state = mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let count = state
            .active_books
            .get_mut(&self.0)
            .expect("book lease exists");
        *count -= 1;
        if *count == 0 {
            state.active_books.remove(&self.0);
        }
        changed.notify_all();
    }
}

fn enter_epub_book(key: &str) -> EpubBookLease {
    let (mutex, changed) = epub_pin_coord();
    let mut state = mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    while state
        .active_ranges
        .iter()
        .any(|(_, range)| range.iter().any(|member| member.contains(key)))
    {
        state = changed
            .wait(state)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
    *state.active_books.entry(key.to_owned()).or_default() += 1;
    EpubBookLease(key.to_owned())
}

/// Owned by the background operation from its first filesystem mutation through
/// its last ledger mutation. It can be borrowed by the purge without reacquiring.
pub(crate) struct EpubRangeLease {
    id: Option<u64>,
    range: Vec<EpubKeyMatch>,
    delete_key: Option<String>,
}

impl EpubRangeLease {
    pub(crate) fn covers_paths_and_descendants(&self, paths: &[PathBuf]) -> bool {
        let mut requested = Vec::new();
        for path in paths {
            EpubPinCoverage::PathAndDescendants(path.clone()).append_matches(&mut requested);
        }
        requested.iter().all(|item| {
            self.range.iter().any(|held| match (held, item) {
                (EpubKeyMatch::Exact(a), EpubKeyMatch::Exact(b)) => a == b,
                (EpubKeyMatch::Prefix(prefix), EpubKeyMatch::Exact(key)) => key.starts_with(prefix),
                (EpubKeyMatch::Prefix(held), EpubKeyMatch::Prefix(requested)) => {
                    requested.starts_with(held)
                }
                (EpubKeyMatch::Exact(_), EpubKeyMatch::Prefix(_)) => false,
            })
        })
    }
}

impl Drop for EpubRangeLease {
    fn drop(&mut self) {
        let Some(id) = self.id else {
            return;
        };
        let (mutex, changed) = epub_pin_coord();
        let mut state = mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state
            .active_ranges
            .retain(|(active_id, _)| *active_id != id);
        if let Some(key) = &self.delete_key {
            state.active_deletions.remove(key);
        }
        changed.notify_all();
    }
}

/// A store operation may rewrite exact keys, slash descendants and virtual
/// entries below these paths. Only overlapping leases and books wait. Never
/// invoke this while holding an individual book guard.
#[cfg(test)]
pub(crate) fn with_epub_pin_coverage<T>(paths: &[PathBuf], action: impl FnOnce() -> T) -> T {
    let _lease = acquire_epub_pin_coverage(paths);
    action()
}

#[cfg(test)]
pub(crate) fn acquire_epub_pin_coverage(paths: &[PathBuf]) -> EpubRangeLease {
    let coverage = paths
        .iter()
        .cloned()
        .map(EpubPinCoverage::PathAndDescendants)
        .collect::<Vec<_>>();
    acquire_epub_pin_ranges(&coverage)
}

pub(crate) fn acquire_epub_book_lease(logical: &Path) -> EpubBookLease {
    enter_epub_book(&epub_cache::src_key(logical))
}

/// A cache-manager deletion must not wait indefinitely for an earlier reader.
pub(crate) fn acquire_epub_delete_coverage(path: &Path) -> Result<EpubRangeLease, String> {
    let key = epub_cache::src_key(path);
    let range = vec![EpubKeyMatch::Exact(key.clone())];
    let (mutex, _) = epub_pin_coord();
    let mut state = mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.active_reads.contains_key(&key)
        || state.active_books.contains_key(&key)
        || state
            .active_ranges
            .iter()
            .any(|(_, active)| ranges_overlap(&range, active))
    {
        return Err("使用中のため削除できませんでした".into());
    }
    state.next_range_id = state
        .next_range_id
        .checked_add(1)
        .expect("range ID exhausted");
    let id = state.next_range_id;
    state.active_ranges.push((id, range.clone()));
    state.active_deletions.insert(key.clone());
    Ok(EpubRangeLease {
        id: Some(id),
        range,
        delete_key: Some(key),
    })
}

pub(crate) fn with_epub_pin_ranges<T>(
    coverage: &[EpubPinCoverage],
    action: impl FnOnce() -> T,
) -> T {
    let _lease = acquire_epub_pin_ranges(coverage);
    action()
}

pub(crate) fn acquire_epub_pin_ranges(coverage: &[EpubPinCoverage]) -> EpubRangeLease {
    let mut range = Vec::new();
    for item in coverage {
        item.append_matches(&mut range);
    }
    if range.is_empty() {
        return EpubRangeLease {
            id: None,
            range,
            delete_key: None,
        };
    }
    let (mutex, changed) = epub_pin_coord();
    let mut state = mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    while state
        .active_ranges
        .iter()
        .any(|(_, active)| ranges_overlap(&range, active))
        || state
            .active_books
            .keys()
            .any(|book| range.iter().any(|member| member.contains(book)))
    {
        state = changed
            .wait(state)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
    state.next_range_id = state
        .next_range_id
        .checked_add(1)
        .expect("range ID exhausted");
    let id = state.next_range_id;
    state.active_ranges.push((id, range.clone()));
    drop(state);
    EpubRangeLease {
        id: Some(id),
        range,
        delete_key: None,
    }
}

/// Install the startup gate once and retain its liveness lock for the process.
pub(crate) fn install_epub_gate(gate: GateOutcome) {
    let _ = EPUB_GATE.set(gate);
}

/// Conversion shares the process-lifetime startup gate with resolution.
/// Call only from a background worker; the guard itself stays owned here.
pub(crate) fn epub_conversion_guard() -> Result<&'static epub_cache::AliveGuard, PdfReadError> {
    match EPUB_GATE.get() {
        Some(GateOutcome::Enabled { guard, .. }) => Ok(guard),
        Some(GateOutcome::Disabled(reason)) => Err(PdfReadError::EpubUnavailable {
            reason: epub_gate_reason_message(reason).into(),
        }),
        None => Err(PdfReadError::EpubUnavailable {
            reason: "起動時の確認が完了していません".into(),
        }),
    }
}

fn is_epub(path: &Path) -> bool {
    classify_read_path(path) == ReadPathClass::Epub
}

fn epub_pinned() -> &'static Mutex<HashMap<String, ReadTargetData>> {
    EPUB_PINNED.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn with_epub_pin_guard<T>(logical: &Path, action: impl FnOnce() -> T) -> T {
    let key = epub_cache::src_key(logical);
    let _book_lease = enter_epub_book(&key);
    let book = EPUB_PIN_GUARDS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(key)
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone();
    let _guard = book.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    action()
}

/// Memory-only lookup; safe for the placeholder decision on the UI thread.
pub fn pinned_epub_target(logical: &Path) -> Option<ReadTarget> {
    if !is_epub(logical) {
        return None;
    }
    let key = epub_cache::src_key(logical);
    let lease = try_enter_epub_read(&key)?;
    let target = epub_pinned()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .cloned()?;
    Some(target.with_read_lease(lease))
}

/// Called while the deletion range is held, before any new resolution is admitted.
pub(crate) fn invalidate_epub_pin_under_delete(path: &Path, generation_id: i64) {
    let key = epub_cache::src_key(path);
    let mut pins = epub_pinned()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if pins.get(&key).is_some_and(|target| {
        matches!(target.stamp, DocumentStamp::Generation { id, .. } if id == generation_id)
    }) {
        pins.remove(&key);
    }
}

#[cfg(test)]
pub(crate) struct TestEpubPin(String);

#[cfg(test)]
impl Drop for TestEpubPin {
    fn drop(&mut self) {
        with_epub_pin_guard(Path::new(&self.0), || {
            epub_pinned().lock().unwrap().remove(&self.0);
        });
    }
}

#[cfg(test)]
pub(crate) fn pin_epub_for_test(logical: &Path, id: i64, pdf_size: u64) -> TestEpubPin {
    let key = epub_cache::src_key(logical);
    with_epub_pin_guard(logical, || {
        epub_pinned().lock().unwrap().insert(
            key.clone(),
            (*generation_target_for_test(logical, id, pdf_size)).clone(),
        );
    });
    TestEpubPin(key)
}

#[cfg(test)]
static EPUB_TEST_FAILURES: OnceLock<Mutex<HashMap<String, TestEpubFailureMode>>> = OnceLock::new();

#[cfg(test)]
#[derive(Clone)]
enum TestEpubFailureMode {
    Always(PdfReadError),
    Once(PdfReadError),
}

#[cfg(test)]
pub(crate) struct TestEpubFailure(String);

#[cfg(test)]
impl Drop for TestEpubFailure {
    fn drop(&mut self) {
        if let Some(failures) = EPUB_TEST_FAILURES.get() {
            failures.lock().unwrap().remove(&self.0);
        }
    }
}

#[cfg(test)]
pub(crate) fn fail_epub_for_test(logical: &Path, error: PdfReadError) -> TestEpubFailure {
    let key = epub_cache::src_key(logical);
    EPUB_TEST_FAILURES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .insert(key.clone(), TestEpubFailureMode::Always(error));
    TestEpubFailure(key)
}

/// The next resolve fails; subsequent resolves use the ordinary test pin/gate.
#[cfg(test)]
pub(crate) fn fail_epub_once_for_test(logical: &Path, error: PdfReadError) -> TestEpubFailure {
    let key = epub_cache::src_key(logical);
    EPUB_TEST_FAILURES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .insert(key.clone(), TestEpubFailureMode::Once(error));
    TestEpubFailure(key)
}

#[cfg(test)]
pub(crate) fn pin_epub_with_source_for_test(
    logical: &Path,
    id: i64,
    pdf_size: u64,
    source: epub_cache::SourceState,
) -> TestEpubPin {
    let guard = pin_epub_for_test(logical, id, pdf_size);
    with_epub_pin_guard(logical, || {
        if let Some(target) = epub_pinned()
            .lock()
            .unwrap()
            .get_mut(&epub_cache::src_key(logical))
        {
            target.display_source_state = Some(source);
        }
    });
    guard
}

#[cfg(test)]
pub(crate) fn pin_epub_with_direction_for_test(
    logical: &Path,
    id: i64,
    pdf_size: u64,
    direction: PdfReadingDirection,
) -> TestEpubPin {
    let guard = pin_epub_for_test(logical, id, pdf_size);
    with_epub_pin_guard(logical, || {
        if let Some(target) = epub_pinned()
            .lock()
            .unwrap()
            .get_mut(&epub_cache::src_key(logical))
        {
            target.epub_direction = Some(direction);
        }
    });
    guard
}

/// Resolve a real published cache row without the process-global startup gate, then keep that
/// immutable generation pinned while a lib test exercises the ordinary PDF worker entry point.
#[cfg(test)]
pub(crate) fn pin_cached_epub_for_test(
    logical: &Path,
    data_dir: &Path,
) -> Result<(TestEpubPin, ReadTarget), PdfReadError> {
    let target = resolve_epub_at(logical, data_dir, epub_pinned())?;
    Ok((TestEpubPin(epub_cache::src_key(logical)), target))
}

#[cfg(test)]
pub(crate) fn generation_target_for_test(logical: &Path, id: i64, pdf_size: u64) -> ReadTarget {
    ReadTargetData {
        read_path: ResolvedReadPath::from_resolution(logical.with_extension("generated.pdf")),
        stamp: DocumentStamp::Generation { id, pdf_size },
        display_source_state: None,
        epub_direction: None,
    }
    .with_read_lease(acquire_epub_read_lease(logical))
}

#[cfg(test)]
pub(crate) fn render_resolved_page_in_process_for_test(
    logical: &Path,
    page_num: u32,
) -> std::io::Result<(u32, u32)> {
    let read = resolve_read_target(logical).map_err(PdfReadError::into_io)?;
    let dll = Path::new("vendor/pdfium/bin");
    let bindings = Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(
        dll.to_str().unwrap(),
    ))
    .map_err(|error| std::io::Error::other(error.to_string()))?;
    let pdfium = Pdfium::new(bindings);
    let mut cache = PdfDocumentCache::new(&pdfium);
    let (response, _) = ipc_render(
        &mut cache,
        &read.read_path.0,
        page_num,
        PdfRenderTarget::LongEdge(96),
        None,
    )?;
    let result = PdfWorkerPool::parse_render_response(&response)?;
    Ok((result.image.width(), result.image.height()))
}

#[cfg(test)]
type RemotePdfTestDirectionLog = std::sync::Arc<std::sync::Mutex<Vec<bool>>>;

#[cfg(test)]
type RemotePdfTestPaths =
    std::sync::Mutex<std::collections::HashMap<PathBuf, RemotePdfTestDirectionLog>>;

#[cfg(test)]
static REMOTE_PDF_TEST_PATHS: std::sync::OnceLock<RemotePdfTestPaths> = std::sync::OnceLock::new();

#[cfg(test)]
pub(crate) struct RemotePdfTestBackend {
    path: PathBuf,
    directions: std::sync::Arc<std::sync::Mutex<Vec<bool>>>,
}

#[cfg(test)]
static REMOTE_RESOLVE_TEST_COUNTS: std::sync::OnceLock<
    std::sync::Mutex<
        std::collections::HashMap<PathBuf, std::sync::Arc<std::sync::atomic::AtomicUsize>>,
    >,
> = std::sync::OnceLock::new();

#[cfg(test)]
pub(crate) struct RemoteResolveTestCounter {
    path: PathBuf,
    count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

#[cfg(test)]
impl RemoteResolveTestCounter {
    pub(crate) fn for_path(path: &Path) -> Self {
        let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        REMOTE_RESOLVE_TEST_COUNTS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .insert(path.to_path_buf(), count.clone());
        Self {
            path: path.to_path_buf(),
            count,
        }
    }

    pub(crate) fn take(&self) -> usize {
        self.count.swap(0, Ordering::SeqCst)
    }
}

#[cfg(test)]
impl Drop for RemoteResolveTestCounter {
    fn drop(&mut self) {
        REMOTE_RESOLVE_TEST_COUNTS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .remove(&self.path);
    }
}

#[cfg(test)]
impl RemotePdfTestBackend {
    pub(crate) fn for_path(path: &Path) -> Self {
        let directions = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        REMOTE_PDF_TEST_PATHS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .insert(path.to_path_buf(), directions.clone());
        Self {
            path: path.to_path_buf(),
            directions,
        }
    }

    pub(crate) fn direction_requests(&self) -> Vec<bool> {
        self.directions.lock().unwrap().clone()
    }
}

#[cfg(test)]
impl Drop for RemotePdfTestBackend {
    fn drop(&mut self) {
        REMOTE_PDF_TEST_PATHS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .remove(&self.path);
    }
}

#[cfg(test)]
fn remote_pdf_test_capture(path: &Path) -> Option<std::sync::Arc<std::sync::Mutex<Vec<bool>>>> {
    REMOTE_PDF_TEST_PATHS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .get(path)
        .cloned()
}

#[cfg(test)]
fn remote_pdf_test_run<T>(
    operation: impl FnOnce(&mut PdfDocumentCache<'_>) -> std::io::Result<T>,
) -> std::io::Result<T> {
    let dll = Path::new("vendor/pdfium/bin");
    let bindings = Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(
        dll.to_str().unwrap(),
    ))
    .map_err(|error| std::io::Error::other(error.to_string()))?;
    let pdfium = Pdfium::new(bindings);
    let mut cache = PdfDocumentCache::new(&pdfium);
    operation(&mut cache)
}

/// Returns a target only when deciding it requires no filesystem or database I/O.
/// The pinned-table lock covers only an in-memory lookup, never source or DB I/O.
fn read_target_without_io(logical: &Path) -> Option<Result<ReadTarget, PdfReadError>> {
    #[cfg(test)]
    if pinned_epub_target(logical).is_some() {
        // The same scoped pin already lets background preflight tests resolve a
        // generation without the process startup gate. The UI async entrance must
        // use that seam too, including resolve_read_target's typed test failures.
        // Production still checks the startup gate before accepting an EPUB pin.
        return Some(resolve_read_target(logical));
    }
    match classify_read_path(logical) {
        ReadPathClass::Passthrough => Some(resolve_read_target(logical)),
        ReadPathClass::Epub => {
            let gate = match EPUB_GATE.get() {
                Some(gate) => gate,
                None => {
                    return Some(Err(PdfReadError::EpubUnavailable {
                        reason: "startup gate has not run".into(),
                    }));
                }
            };
            if let Err(error) = ensure_epub_gate(gate) {
                return Some(Err(error));
            }
            pinned_epub_target(logical).map(Ok)
        }
    }
}

/// EPUB resolution can stat the source and access SQLite; call that branch only
/// from a background thread. The PDF passthrough branch performs no I/O.
pub fn resolve_read_target(logical: &Path) -> Result<ReadTarget, PdfReadError> {
    #[cfg(test)]
    if let Some(count) = REMOTE_RESOLVE_TEST_COUNTS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .get(logical)
        .cloned()
    {
        count.fetch_add(1, Ordering::SeqCst);
    }
    #[cfg(test)]
    if let Some(error) = EPUB_TEST_FAILURES.get().and_then(|failures| {
        let key = epub_cache::src_key(logical);
        let mut failures = failures.lock().unwrap();
        match failures.get(&key).cloned() {
            Some(TestEpubFailureMode::Always(error)) => Some(error),
            Some(TestEpubFailureMode::Once(error)) => {
                failures.remove(&key);
                Some(error)
            }
            None => None,
        }
    }) {
        return Err(error);
    }
    #[cfg(test)]
    if let Some(read) = pinned_epub_target(logical) {
        // Test seam: worker-entry tests can exercise cache hits without
        // starting the process-global conversion gate or a PDFium process.
        return Ok(read);
    }
    resolve_read_target_with(logical, |logical| {
        let gate = EPUB_GATE
            .get()
            .ok_or_else(|| PdfReadError::EpubUnavailable {
                reason: "startup gate has not run".into(),
            })?;
        ensure_epub_gate(gate)?;
        resolve_epub_at(logical, &crate::data_dir::get(), epub_pinned())
    })
}

/// All source stat and database work belongs in `resolve_epub`; the PDF branch
/// returns before calling it.
fn resolve_read_target_with(
    logical: &Path,
    resolve_epub: impl FnOnce(&Path) -> Result<ReadTarget, PdfReadError>,
) -> Result<ReadTarget, PdfReadError> {
    match classify_read_path(logical) {
        ReadPathClass::Passthrough => Ok(passthrough_read_target(logical)),
        ReadPathClass::Epub => resolve_epub(logical),
    }
}

fn ensure_epub_gate(gate: &GateOutcome) -> Result<(), PdfReadError> {
    if let GateOutcome::Disabled(reason) = gate {
        Err(PdfReadError::EpubUnavailable {
            reason: epub_gate_reason_message(reason).into(),
        })
    } else {
        Ok(())
    }
}

fn epub_gate_reason_message(reason: &epub_cache::GateReason) -> String {
    match reason {
        epub_cache::GateReason::Lock(_) => "変換キャッシュを使用できません".into(),
        epub_cache::GateReason::Schema(_) => "変換キャッシュのデータを読み込めません".into(),
        epub_cache::GateReason::Cleanup(_) => "変換キャッシュの安全確認に失敗しました".into(),
    }
}

fn resolve_epub_at(
    logical: &Path,
    data_dir: &Path,
    pinned: &Mutex<HashMap<String, ReadTargetData>>,
) -> Result<ReadTarget, PdfReadError> {
    let key = epub_cache::src_key(logical);
    let read_lease = enter_epub_read(&key);
    let _book_lease = enter_epub_book(&key);
    if let Some(target) = pinned
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .cloned()
    {
        return Ok(target.with_read_lease(read_lease));
    }
    let candidate = (|| -> Result<ReadTargetData, PdfReadError> {
        let source = match std::fs::metadata(logical) {
            Ok(metadata) => epub_cache::source_state(&metadata),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(PdfReadError::NotConverted);
            }
            Err(error) => return Err(error.into()),
        };
        let mut db = EpubCache::open_at(data_dir).map_err(|error| {
            PdfReadError::Other(Arc::new(std::io::Error::other(format!("{error:?}"))))
        })?;
        let row = db
            .current_generation(&key)
            .map_err(|error| {
                PdfReadError::Other(Arc::new(std::io::Error::other(format!("{error:?}"))))
            })?
            .ok_or(PdfReadError::NotConverted)?;
        if row.src_state != source {
            return Err(PdfReadError::NotConverted);
        }
        match std::fs::metadata(&row.pdf_file) {
            Ok(metadata) if metadata.is_file() => {}
            Ok(_) => return Err(PdfReadError::NotConverted),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                db.detach_missing(&key, row.generation_id)
                    .map_err(|error| {
                        PdfReadError::Other(Arc::new(std::io::Error::other(format!("{error:?}"))))
                    })?;
                return Err(PdfReadError::NotConverted);
            }
            Err(error) => return Err(error.into()),
        }
        db.touch_current(&key, row.generation_id).map_err(|error| {
            PdfReadError::Other(Arc::new(std::io::Error::other(format!("{error:?}"))))
        })?;
        Ok(ReadTargetData {
            read_path: ResolvedReadPath::from_resolution(row.pdf_file),
            stamp: DocumentStamp::Generation {
                id: row.generation_id,
                pdf_size: row.pdf_size,
            },
            display_source_state: Some(source),
            epub_direction: parse_epub_direction_name(&row.direction),
        })
    })();
    with_epub_pin_guard(logical, || {
        if let Some(existing) = pinned
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&key)
            .cloned()
        {
            return Ok(existing.with_read_lease(read_lease));
        }
        let target = candidate?;
        if let Some(expected) = target.display_source_state {
            let actual = match std::fs::metadata(logical) {
                Ok(metadata) => epub_cache::source_state(&metadata),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Err(PdfReadError::NotConverted);
                }
                Err(error) => return Err(error.into()),
            };
            if actual != expected {
                return Err(PdfReadError::NotConverted);
            }
        }
        let mut pinned = pinned
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        pinned.insert(key, target.clone());
        Ok(target.with_read_lease(read_lease))
    })
}

/// PDF レンダ要求の優先度 (3 段階)。
///
/// `Critical` はフルスクリーンで今まさに表示中のページや、ユーザーが Enter で開いた
/// PDF の `enumerate_pages_async` など、ユーザーが即座の応答を待っているもの。
/// `HighNormal` はサムネイルグリッドで現在画面に見えている可視セル (`req.priority=true`)。
/// `Normal` は先読み・サムネイル・アイドル品質アップグレードなど画面外。
///
/// dispatcher の pop 順: `Critical → HighNormal → Normal`。
///
/// **lane ごとの静的予約**: プールが 2 ワーカー以上ある場合、HighNormal + Normal の
/// 同時実行数を `worker_count - 1` (最低 1) に制限し、残り 1 ワーカーを Critical 用に
/// 温存する。さらに Normal の開始上限だけを `worker_count - 2` (最低 1) に下げ、
/// Normal が何件積まれても HighNormal が開始できる枠を 1 つ残す。グリッドで先読みが
/// 全ワーカーを埋めて、Critical な enumerate や表示待ちの HighNormal が in-flight な
/// Normal IPC の終了を待つ状態を防ぐ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobPriority {
    Critical,
    /// 可視セルのサムネ render。`req.priority=true` の grid item から来る。
    /// Critical 予約下では `worker_count - 1` まで開始でき、Normal より 1 枠多い。
    HighNormal,
    Normal,
}

/// `pool.execute` で cancel が立った時の待ちポリシー。
///
/// 通常 (`AbortOnCancel`) は cancel 検出と同時に `Err(Interrupted)` で early bail し、
/// dispatch 済み IPC があれば結果は dispatcher が silently 捨てる。これが既存挙動。
///
/// `HarvestOnCancel` は cancel が立っても reply を待ち続け、in-flight IPC があれば
/// 結果を受け取って caller に渡す。caller (= `load_one_cached`) は cache 保存に進める
/// ので「PDFium が既に処理した高価な render 結果」が捨てられず、ユーザが同フォルダに
/// 戻ったとき cache hit になる。
///
/// `HarvestOnCancel` は thumbnail PDF render の cache-savable 経路と、agent の
/// 読み取り枠を実際の IPC 完了まで保持する経路で使う。待つだけで保存は行わない。
/// 既存の enumerate / Critical / background catch-up / bulk cache creator は `AbortOnCancel` の
/// まま。詳細は [docs/pdf-pool-harvest-on-cancel-plan.md](../docs/pdf-pool-harvest-on-cancel-plan.md)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelWaitPolicy {
    /// cancel.load() が true になった瞬間に `Err(Interrupted)` で抜ける (既存挙動)。
    AbortOnCancel,
    /// cancel が立っても reply を待ち続ける。in-flight IPC の結果を harvest できる。
    HarvestOnCancel,
}

// Share the production cancellation/harvest loop with deterministic receive tests.
fn wait_for_pool_reply<T>(
    mut receive: impl FnMut(std::time::Duration) -> Result<std::io::Result<T>, mpsc::RecvTimeoutError>,
    cancel: Option<&Arc<AtomicBool>>,
    cancel_policy: CancelWaitPolicy,
    perf_key: Option<&str>,
) -> std::io::Result<T> {
    let t_wait = std::time::Instant::now();
    let mut harvest_logged = false;
    loop {
        match receive(std::time::Duration::from_millis(50)) {
            Ok(result) => return result,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Some(c) = cancel
                    && c.load(Ordering::Relaxed)
                {
                    match cancel_policy {
                        CancelWaitPolicy::AbortOnCancel => {
                            if crate::perf::is_enabled() {
                                let waited_ms = t_wait.elapsed().as_secs_f64() * 1000.0;
                                crate::perf::event(
                                    "pdf",
                                    "pool_cancel_requester",
                                    perf_key,
                                    0,
                                    &[("waited_ms", serde_json::Value::from(waited_ms))],
                                );
                            }
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::Interrupted,
                                "cancelled while waiting for reply",
                            ));
                        }
                        CancelWaitPolicy::HarvestOnCancel => {
                            // 初回のみ perf イベント (harvest 待ちが発動した旨)。
                            // 以降は同じループで何度 cancel.load() が true でも追加発火しない。
                            if !harvest_logged {
                                harvest_logged = true;
                                if crate::perf::is_enabled() {
                                    let waited_ms = t_wait.elapsed().as_secs_f64() * 1000.0;
                                    crate::perf::event(
                                        "pdf",
                                        "pool_cancel_harvest_wait",
                                        perf_key,
                                        0,
                                        &[("waited_ms", serde_json::Value::from(waited_ms))],
                                    );
                                }
                            }
                            // 待ち継続 → 次の iteration で reply を待つ
                        }
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    "pdf-pool dispatcher disconnected",
                ));
            }
        }
    }
}

// -----------------------------------------------------------------------
// Context epoch (render ジョブの世代管理)
// -----------------------------------------------------------------------

/// Publication never initializes the pool or takes its queue lock.
fn wake_render_epoch_maintenance() {
    if let Some(pool) = initialized_pool()
        && let Some(wake) = pool.maintenance_wake.as_ref()
    {
        try_wake_epoch_maintenance(wake);
    }
}

fn try_wake_epoch_maintenance(wake: &mpsc::SyncSender<()>) {
    if let Err(mpsc::TrySendError::Disconnected(())) = wake.try_send(()) {
        RENDER_EPOCH_MAINTENANCE_FAILED.store(true, Ordering::Release);
    }
    // Full coalesces with the existing wake, which reads latest state.
}

static RENDER_EPOCH_MAINTENANCE_FAILED: AtomicBool = AtomicBool::new(false);

/// UI reports the rare failure once through its existing notification path.
pub(crate) fn take_render_epoch_maintenance_failure() -> bool {
    RENDER_EPOCH_MAINTENANCE_FAILED.swap(false, Ordering::AcqRel)
}

/// `promote_to_high_normal` の結果統計。
#[derive(Debug, Default, Clone, Copy)]
pub struct PromoteStats {
    /// Normal lane から HighNormal lane に移動したジョブ数
    pub promoted: usize,
    /// 既に HighNormal 以上の lane に居て match したジョブ数
    /// (= 移動不要だった)。grid 用 API は HighNormal のみ、fullscreen 用
    /// API は HighNormal + Critical を数える。
    pub already_high: usize,
    /// `keys` の中で pool 内 (Normal/HighNormal) に見つからなかったキー数
    /// (= in-flight / completed / never sent)
    pub not_found_keys: usize,
}

/// 現在 visible な PDF サムネジョブを Normal → HighNormal に昇格。スクロール後に
/// 「prefetch として enqueue されたが今は可視」になったジョブを worker 取り出し時に
/// 優先される lane に移す。Critical / in-flight ジョブは touch しない。
///
/// `keys` は perf_key 集合 (= `pdf_page_perf_key(path, page_num)` で生成された文字列)。
/// Uninitialized pools return all requested keys as not found, without startup.
/// Matching requires the same current viewer owner/generation (or explicit
/// Unscoped target), together with the perf key.
pub fn promote_to_high_normal(keys: &HashSet<String>, target: &PdfRenderValidity) -> PromoteStats {
    let Some(pool) = initialized_pool() else {
        return PromoteStats {
            promoted: 0,
            already_high: 0,
            not_found_keys: keys.len(),
        };
    };
    pool.promote_to_high_normal_impl(keys, target, PromoteScope::GridVisible)
}

/// 現在 fullscreen に表示する PDF ページのジョブを Normal → HighNormal に昇格。
///
/// [`promote_to_high_normal`] と同じ queue 移動を使うが、すでに Critical に居る
/// match も `already_high` として found 扱いにする。これにより、新規 fullscreen
/// load が Critical で enqueue 済みの場合に `not_found` retry を永続させず、
/// Critical からの降格も行わない。
pub fn promote_fullscreen_to_high_normal(
    keys: &HashSet<String>,
    target: &PdfRenderValidity,
) -> PromoteStats {
    let Some(pool) = initialized_pool() else {
        return PromoteStats {
            promoted: 0,
            already_high: 0,
            not_found_keys: keys.len(),
        };
    };
    pool.promote_to_high_normal_impl(keys, target, PromoteScope::FullscreenCurrent)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PromoteScope {
    GridVisible,
    FullscreenCurrent,
}

/// PDF pool queue の状態 snapshot (perf 用)。
#[derive(Debug, Default, Clone)]
pub struct PoolQueueSnapshot {
    pub critical: usize,
    pub high_normal: usize,
    pub normal: usize,
    pub in_flight: usize,
    /// in-flight ジョブの age (ms)。空なら全要素 0。
    pub in_flight_age_ms_max: f64,
    pub in_flight_age_ms_p95: f64,
    pub in_flight_age_ms_p50: f64,
}

/// PDF pool の現在の queue 状態を取得。pool 未初期化なら `None` (= snapshot emit skip)。
/// 定期 (1 秒に 1 回程度) で App 側から呼ぶ。
pub fn pool_queue_snapshot() -> Option<PoolQueueSnapshot> {
    let pool = initialized_pool()?;
    let (mtx, _cv) = &*pool.queue;
    let q = mtx.lock().ok()?;
    let now = std::time::Instant::now();
    let mut ages_ms: Vec<f64> = q
        .in_flight_started_at
        .iter()
        .filter_map(|slot| slot.map(|t| now.saturating_duration_since(t).as_secs_f64() * 1000.0))
        .collect();
    ages_ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let max = ages_ms.last().copied().unwrap_or(0.0);
    // Codex P3 対応: n が小さい (2-3) ときの p95 計算。
    // 設定範囲は最大 10 なので in-flight も 20 未満。`(n * 0.95) as usize - 1` だと
    // n=1: -1 で underflow / n=2: 0.9 → 0 で 1番目 / n=3: 1.85 → 1 で 2番目 で max が出ない。
    // 「上位 5% のうちの最大」= ceil(0.95 * n) - 1 番目 (= 最後尾 1 件残し)、n<20 は max 扱い。
    let p95 = if ages_ms.is_empty() {
        0.0
    } else if ages_ms.len() < 20 {
        max
    } else {
        let idx = ((ages_ms.len() as f64) * 0.95).ceil() as usize - 1;
        ages_ms[idx.min(ages_ms.len() - 1)]
    };
    let p50 = if ages_ms.is_empty() {
        0.0
    } else {
        ages_ms[ages_ms.len() / 2]
    };
    Some(PoolQueueSnapshot {
        critical: q.critical.len(),
        high_normal: q.high_normal.len(),
        normal: q.normal.len(),
        in_flight: ages_ms.len(),
        in_flight_age_ms_max: max,
        in_flight_age_ms_p95: p95,
        in_flight_age_ms_p50: p50,
    })
}

pub(crate) fn take_pool_open_deferred_stats() -> Option<OpenDeferredStats> {
    let pool = initialized_pool()?;
    let (mtx, _cv) = &*pool.queue;
    let mut q = mtx.lock().ok()?;
    Some(std::mem::take(&mut q.open_deferred_since_snapshot))
}

/// Critical 用ワーカー予約フラグ。
///
/// 既定で `true` (常時 ON)。グリッド表示中・フルスクリーン中どちらでも Critical は
/// `pool_dispatch` の wait_ms がほぼ 0 になる。`false` にする呼び出しは現状無いが、
/// 将来「対話 UI を一切使わないバルク処理を一時的に走らせる」用途のため API は残す。
static CRITICAL_RESERVATION_ACTIVE: AtomicBool = AtomicBool::new(true);

/// 予約モードを切り替える (将来のバルク処理拡張用)。現状の通常運用では呼び出さない。
pub fn set_critical_reservation(active: bool) {
    CRITICAL_RESERVATION_ACTIVE.store(active, Ordering::Relaxed);
}

fn critical_reservation_active() -> bool {
    CRITICAL_RESERVATION_ACTIVE.load(Ordering::Relaxed)
}

use pdfium_render::prelude::*;

// -----------------------------------------------------------------------
// 定数
// -----------------------------------------------------------------------

/// ワーカープロセス起動時の引数。main.rs と pdf_loader.rs の両方で参照。
pub const PDF_WORKER_ARG: &str = "--pdf-worker";

const PDF_WORKER_READY_PREFIX: &str = "MIV_PDF_WORKER_READY_V1";
const PDF_WORKER_READY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
const PDF_PASSWORD_REQUIRED_MARKER: &str = "MIV_PDF_PASSWORD_REQUIRED";

/// Windows: ワーカープロセスがコンソールウィンドウを表示しないようにするフラグ。
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

// -----------------------------------------------------------------------
// PDFium DLL 埋め込み & 展開
// -----------------------------------------------------------------------

// portable ビルドでは埋め込まず exe 隣の loose pdfium.dll を使う (native_assets 参照)。
#[cfg(not(feature = "portable"))]
static PDFIUM_DLL_BYTES: &[u8] = include_bytes!("../vendor/pdfium/bin/pdfium.dll");

static DLL_PATH: OnceLock<Result<PathBuf, String>> = OnceLock::new();

fn ensure_dll_extracted() -> Result<&'static PathBuf, String> {
    DLL_PATH
        .get_or_init(|| {
            #[cfg(feature = "portable")]
            {
                crate::native_assets::bundled("pdfium.dll")
            }
            #[cfg(not(feature = "portable"))]
            {
                let dir = crate::data_dir::get();
                std::fs::create_dir_all(&dir)
                    .map_err(|e| format!("data_dir create failed: {e}"))?;
                let dll_path = dir.join("pdfium.dll");
                crate::data_dir::extract_embedded_file(&dll_path, PDFIUM_DLL_BYTES, "pdfium.dll")
                    .map_err(|e| format!("pdfium.dll extract failed: {e}"))?;
                Ok(dll_path)
            }
        })
        .as_ref()
        .map_err(|e| e.clone())
}

// -----------------------------------------------------------------------
// 共通 PDFium 操作 (IPC ワーカー / in-process ワーカー両方で使用)
// -----------------------------------------------------------------------

// ── ページコンテンツ解析 ──

/// ページ内のオブジェクトを走査し、ラスター/ベクターを判定する。
fn analyze_page_content(page: &PdfPage) -> PdfPageContentType {
    let mut has_vector = false;
    let mut image_sizes: Vec<(u32, u32)> = Vec::new();

    analyze_objects(page.objects().iter(), &mut has_vector, &mut image_sizes);

    if has_vector || image_sizes.is_empty() {
        return PdfPageContentType::Vector;
    }

    // ラスターのみ: 単一画像ならそのサイズ、複数タイルなら合算推定
    if image_sizes.len() == 1 {
        let (w, h) = image_sizes[0];
        PdfPageContentType::Raster { w, h }
    } else {
        estimate_tiled_size(&image_sizes)
    }
}

/// オブジェクトイテレータを走査し、ベクター要素の有無と画像サイズを収集する。
/// XObjectForm は再帰的に走査する。
fn analyze_objects<'a>(
    iter: impl Iterator<Item = PdfPageObject<'a>>,
    has_vector: &mut bool,
    image_sizes: &mut Vec<(u32, u32)>,
) {
    for obj in iter {
        if *has_vector {
            return; // 早期打ち切り
        }
        match obj {
            PdfPageObject::Image(ref img) => {
                let w = img.width().unwrap_or(0).max(0) as u32;
                let h = img.height().unwrap_or(0).max(0) as u32;
                if w > 0 && h > 0 {
                    image_sizes.push((w, h));
                }
            }
            PdfPageObject::Text(ref txt) => {
                if is_visible_text(txt) {
                    *has_vector = true;
                }
            }
            PdfPageObject::Path(_) | PdfPageObject::Shading(_) => {
                *has_vector = true;
            }
            PdfPageObject::XObjectForm(ref form) => {
                analyze_objects(form.iter(), has_vector, image_sizes);
            }
            PdfPageObject::Unsupported(_) => {}
        }
    }
}

/// テキストオブジェクトが可視かどうかを判定する。
/// OCR テキストレイヤー (Invisible モードまたは完全透明) は不可視と見なす。
fn is_visible_text(txt: &PdfPageTextObject) -> bool {
    // render_mode が Invisible 系なら不可視
    let mode = txt.render_mode();
    if matches!(
        mode,
        PdfPageTextRenderMode::Invisible | PdfPageTextRenderMode::InvisibleClipping
    ) {
        return false;
    }
    // フィルカラーとストロークカラーの両方が完全透明なら不可視
    let fill_alpha = txt.fill_color().ok().map(|c| c.alpha()).unwrap_or(255);
    let stroke_alpha = txt.stroke_color().ok().map(|c| c.alpha()).unwrap_or(255);
    if fill_alpha == 0 && stroke_alpha == 0 {
        return false;
    }
    true
}

/// 複数タイル画像の合算サイズを推定する。
/// 同じ幅のタイルが縦に並んでいると仮定し合算する。
/// 推定できなければ最大画像のサイズを返す。
fn estimate_tiled_size(sizes: &[(u32, u32)]) -> PdfPageContentType {
    // 全タイルの幅が一致しているか確認 (横タイリング)
    let all_same_w = sizes.windows(2).all(|p| p[0].0 == p[1].0);
    if all_same_w {
        let w = sizes[0].0;
        let h: u32 = sizes.iter().map(|(_, h)| h).sum();
        return PdfPageContentType::Raster { w, h };
    }
    // 全タイルの高さが一致しているか確認 (縦タイリング)
    let all_same_h = sizes.windows(2).all(|p| p[0].1 == p[1].1);
    if all_same_h {
        let w: u32 = sizes.iter().map(|(w, _)| w).sum();
        let h = sizes[0].1;
        return PdfPageContentType::Raster { w, h };
    }
    // 推定不可: 最大面積の画像サイズを返す
    let (w, h) = sizes
        .iter()
        .max_by_key(|(w, h)| (*w as u64) * (*h as u64))
        .copied()
        .unwrap_or((0, 0));
    PdfPageContentType::Raster { w, h }
}

/// Parent-side scheduling identity for one PDF document.
///
/// Unlike [PdfDocumentCacheKey], this intentionally omits metadata. The parent uses it only
/// to decide whether an open admission permit is needed; the worker remains the correctness
/// authority and continues comparing path, password, mtime, and size.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PdfDocumentIdentity {
    path: ResolvedReadPath,
    password: Option<Box<str>>,
}

#[derive(Clone, PartialEq, Eq)]
struct PdfDocumentCacheKey {
    path: PathBuf,
    password: Option<Box<str>>,
    modified: std::time::SystemTime,
    file_size: u64,
}

impl PdfDocumentCacheKey {
    fn from_request(path: &Path, password: Option<&str>) -> std::io::Result<Self> {
        let metadata = std::fs::metadata(path)?;
        Ok(Self {
            path: path.to_path_buf(),
            password: password.map(|value| value.to_owned().into_boxed_str()),
            modified: metadata.modified()?,
            file_size: metadata.len(),
        })
    }

    fn mtime_seconds(&self) -> i64 {
        self.modified
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map_or(0, |duration| duration.as_secs() as i64)
    }
}

/// 前回の document と今回 stat した要求が同じ PDF を指す場合だけ再利用する。
/// `requested=None` は stat 失敗を表し、古い document を決して再利用しない。
fn should_reuse_pdf_document(
    cached: Option<&PdfDocumentCacheKey>,
    requested: Option<&PdfDocumentCacheKey>,
) -> bool {
    matches!((cached, requested), (Some(cached), Some(requested)) if cached == requested)
}

/// 1 プロセスがこれまでに見たパスワード。同じ文字列は 1 度しか確保しない。
///
/// `Pdfium::load_pdf_from_file` は `password: Option<&'a str>` の `'a` を `&'a Pdfium` と
/// 同じにしているため、開いた document を長く持つとパスワード文字列も同じだけ生かす必要が
/// ある。実際には PDFium が `FPDF_LoadCustomDocument` の中でコピーし、返される
/// `PdfDocument` はパスワードを保持しない (保持するのは file-access reader だけ) ので、
/// これは API 側の過剰制約である。
///
/// `&'static str` にすれば、lifetime の transmute を書かずに署名を満たせる。確保量は
/// **そのプロセスが実際に使った相異なるパスワードの数**に等しく、パスワード付き PDF を
/// 開かなければ 0 のままになる。
static INTERNED_PDF_PASSWORDS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

fn interned_pdf_password(value: &str) -> &'static str {
    let mut interned = INTERNED_PDF_PASSWORDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(found) = interned.iter().copied().find(|known| *known == value) {
        return found;
    }
    let leaked: &'static str = Box::leak(value.to_owned().into_boxed_str());
    interned.push(leaked);
    leaked
}

struct CachedPdfDocument<'pdfium> {
    document: PdfDocument<'pdfium>,
    key: PdfDocumentCacheKey,
}

impl<'pdfium> CachedPdfDocument<'pdfium> {
    fn open(pdfium: &'pdfium Pdfium, key: PdfDocumentCacheKey) -> std::io::Result<Self> {
        let password = key.password.as_deref().map(interned_pdf_password);
        let document = pdfium
            .load_pdf_from_file(&key.path, password)
            .map_err(pdfium_open_error)?;
        Ok(Self { document, key })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct PdfDocumentAccessMetrics {
    open_us: u64,
    doc_reused: bool,
}

/// PDF worker process ごとの「直前 1 冊」キャッシュ。
///
/// 毎要求で metadata を取り直し、path/password/mtime/size の全てが一致するときだけ
/// document を再利用する。stat 失敗時は古い document を即座に閉じる。
struct PdfDocumentCache<'pdfium> {
    pdfium: &'pdfium Pdfium,
    cached: Option<CachedPdfDocument<'pdfium>>,
}

impl<'pdfium> PdfDocumentCache<'pdfium> {
    fn new(pdfium: &'pdfium Pdfium) -> Self {
        Self {
            pdfium,
            cached: None,
        }
    }

    fn release_path(&mut self, path: &Path) {
        if self
            .cached
            .as_ref()
            .is_some_and(|entry| entry.key.path == path)
        {
            self.cached = None;
        }
    }

    fn with_document<T>(
        &mut self,
        path: &Path,
        password: Option<&str>,
        operation: impl FnOnce(&PdfDocument<'pdfium>, &PdfDocumentCacheKey) -> std::io::Result<T>,
    ) -> std::io::Result<(T, PdfDocumentAccessMetrics)> {
        let requested = PdfDocumentCacheKey::from_request(path, password);
        let doc_reused = should_reuse_pdf_document(
            self.cached.as_ref().map(|cached| &cached.key),
            requested.as_ref().ok(),
        );
        if !doc_reused {
            self.cached = None;
        }
        let requested = requested?;
        let open_us = if doc_reused {
            0
        } else {
            let open_started = std::time::Instant::now();
            let opened = CachedPdfDocument::open(self.pdfium, requested);
            let open_us = duration_us(open_started.elapsed());
            self.cached = Some(opened?);
            open_us
        };
        let cached = self
            .cached
            .as_ref()
            .expect("PDF document cache populated before operation");
        let result = operation(&cached.document, &cached.key)?;
        Ok((
            result,
            PdfDocumentAccessMetrics {
                open_us,
                doc_reused,
            },
        ))
    }
}

/// PDF のページ一覧を列挙する (コアロジック)。
fn core_enumerate(document: &PdfDocument<'_>, key: &PdfDocumentCacheKey) -> Vec<PdfPageEntry> {
    let count = document.pages().len() as u32;
    (0..count)
        .map(|i| PdfPageEntry {
            page_num: i,
            mtime: key.mtime_seconds(),
            file_size: key.file_size,
        })
        .collect()
}

fn pdfium_open_error(error: PdfiumError) -> std::io::Error {
    if matches!(
        &error,
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError)
    ) {
        std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            PDF_PASSWORD_REQUIRED_MARKER,
        )
    } else {
        std::io::Error::other(format!("{error}"))
    }
}

/// subprocess IPC 後も失われない marker を正本にし、旧 worker の英語 Display も許容する。
pub(crate) fn is_password_required_error(error: &std::io::Error) -> bool {
    if let Some(typed) = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<PdfReadError>())
    {
        return matches!(typed, PdfReadError::PasswordRequired);
    }
    let message = error.to_string();
    message.contains(PDF_PASSWORD_REQUIRED_MARKER)
        || message.contains("Password")
        || message.contains("password")
}

// **lopdf fast-path 検討 (撤回、v1.0.0 開発中)**:
// `Document::load` は eager に全オブジェクトをパースする実装で、PDFium の lazy
// 経路 (warm 0.4ms p50) より 200-12000x 遅いことが `examples/bench_pdf_count.rs`
// で判明した (lopdf p50=77ms、p99=5344ms)。production cold 開封 (824-1338ms) を
// 改善する目的だったが、lopdf を挟むと逆に CPU で 76ms-7s 上乗せされるので採用見送り。
// 改善するなら自前 xref パーサーが必要 (= docs/pdf-page-count-cache-plan.md の
// Option B、工数 3-5 日)。`examples/bench_pdf_count.rs` (dev-dependencies)
// に比較ベンチマークを残してあるので、将来再検討する際の比較ベースに使える。

// -----------------------------------------------------------------------
// バイナリプロトコル (stdin/stdout IPC)
// -----------------------------------------------------------------------
//
// リクエスト (main → worker):
//   [4B msg_len LE][1B msg_type][payload]
//     Enumerate (1): [2B path_len][path_utf8][2B pw_len][pw_utf8]
//     Render    (2): [2B path_len][path_utf8][4B page_num][4B target_px][2B pw_len][pw_utf8]
//     Shutdown  (3): (no payload)
//     Open      (7): [2B path_len][path_utf8][2B pw_len][pw_utf8]
//     DisplayRender (5):
//       [2B path_len][path_utf8][4B page_num][4B viewport_w][4B viewport_h]
//       [1B fit_mode][1B swap_page_axes][2B pw_len][pw_utf8]
//     Render / DisplayRender の末尾: [1B collect_metrics]
//
// レスポンス (worker → main):
//   [4B msg_len LE][1B status][payload]
//     Success (0):
//       Enumerate: [4B page_count][per page: 8B mtime LE + 8B file_size LE][1B direction]
//       Render:    [4B width][4B height][rgba_bytes...]
//       Render metrics (perf 有効時だけ Render success の次フレーム):
//         [4B magic PDM1][1B version][1B doc_reused][9 * 8B counters]
//     Error (1): [error_message_utf8]

const MSG_ENUMERATE: u8 = 1;
const MSG_RENDER: u8 = 2;
const MSG_SHUTDOWN: u8 = 3;
/// PDF document info (Title / Author / Subject / Keywords) を返す。
/// 全文検索インデクサが PDF メタ情報を ingest するために使う (§16 step 17)。
const MSG_GET_INFO: u8 = 4;
const MSG_DISPLAY_RENDER: u8 = 5;
const MSG_ANALYZE_PAGE: u8 = 6;
const MSG_OPEN: u8 = 7;
/// 全ページの用紙寸法だけを 1 往復で取る。
///
/// PDFium の `FPDF_GetPageSizeByIndexF` はページを読み込まずに寸法を返すので、
/// レンダリングもサムネイルも要らない。見開きの単独表示と横長分割はページが横長かを
/// 知る必要があり、それをサムネイルカタログに頼っていたため、**まだサムネイルを
/// 作っていない PDF ではどちらも黙って効かなかった** (2026-08-26 に利用者報告)。
const MSG_PAGE_SIZES: u8 = 8;
const MSG_RELEASE_DOCUMENT: u8 = 9;
const STATUS_OK: u8 = 0;
const STATUS_ERR: u8 = 1;
const RENDER_METRICS_MAGIC: &[u8; 4] = &[0x50, 0x44, 0x4d, 0x31];
const RENDER_METRICS_VERSION: u8 = 2;
const RENDER_METRICS_LEN: usize = 4 + 1 + 1 + 9 * std::mem::size_of::<u64>();

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct WorkerRenderMetrics {
    open_us: u64,
    page_us: u64,
    render_us: u64,
    doc_reused: bool,
    serialize_us: u64,
    write_us: u64,
    response_bytes: u64,
    wire_bytes: u64,
    write_calls: u64,
    flush_calls: u64,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct ParentReadMetrics {
    /// 最初の pipe read が完了してから画像フレームを読み終えるまで。
    /// 最初の read の block 時間には worker render 待ちが混ざるため除外する。
    read_us: u64,
    wire_bytes: u64,
    read_calls: u64,
    /// BufReader の内側で ChildStdout.read が呼ばれた回数と返却 byte 数。
    /// 最終 read が次の metrics frame まで先読みした場合は wire_bytes より大きくなり得る。
    pipe_bytes: u64,
    pipe_read_calls: u64,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct WriteCounterSnapshot {
    bytes: u64,
    write_calls: u64,
    flush_calls: u64,
}

struct CountingWriter<W> {
    inner: W,
    counters: WriteCounterSnapshot,
}

impl<W> CountingWriter<W> {
    fn new(inner: W) -> Self {
        Self {
            inner,
            counters: WriteCounterSnapshot::default(),
        }
    }

    fn snapshot(&self) -> WriteCounterSnapshot {
        self.counters
    }
}

impl<W: Write> Write for CountingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.counters.write_calls = self.counters.write_calls.saturating_add(1);
        let written = self.inner.write(buf)?;
        self.counters.bytes = self.counters.bytes.saturating_add(written as u64);
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.counters.flush_calls = self.counters.flush_calls.saturating_add(1);
        self.inner.flush()
    }

    fn write_all(&mut self, buf: &[u8]) -> std::io::Result<()> {
        // StdoutLock / LineWriter の specialized write_all を維持する。
        self.counters.write_calls = self.counters.write_calls.saturating_add(1);
        self.inner.write_all(buf)?;
        self.counters.bytes = self.counters.bytes.saturating_add(buf.len() as u64);
        Ok(())
    }
}

#[derive(Default)]
struct ReadMeasurementState {
    first_read_completed_at: Option<std::time::Instant>,
    bytes: u64,
    calls: u64,
}

struct CountingReader<R> {
    inner: R,
    measurement: Option<ReadMeasurementState>,
}

impl<R> CountingReader<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            measurement: None,
        }
    }

    fn begin_measurement(&mut self) {
        self.measurement = Some(ReadMeasurementState::default());
    }

    fn finish_measurement(&mut self) -> ParentReadMetrics {
        let Some(state) = self.measurement.take() else {
            return ParentReadMetrics::default();
        };
        let read_us = state
            .first_read_completed_at
            .map(|first| duration_us(first.elapsed()))
            .unwrap_or(0);
        ParentReadMetrics {
            read_us,
            wire_bytes: state.bytes,
            read_calls: state.calls,
            pipe_bytes: 0,
            pipe_read_calls: 0,
        }
    }
}

impl<R: Read> Read for CountingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let read = self.inner.read(buf)?;
        if let Some(state) = self.measurement.as_mut() {
            state.calls = state.calls.saturating_add(1);
            state.bytes = state.bytes.saturating_add(read as u64);
            if read > 0 && state.first_read_completed_at.is_none() {
                state.first_read_completed_at = Some(std::time::Instant::now());
            }
        }
        Ok(read)
    }
}

fn duration_us(duration: std::time::Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

fn counter_delta(
    before: WriteCounterSnapshot,
    after: WriteCounterSnapshot,
) -> WriteCounterSnapshot {
    WriteCounterSnapshot {
        bytes: after.bytes.saturating_sub(before.bytes),
        write_calls: after.write_calls.saturating_sub(before.write_calls),
        flush_calls: after.flush_calls.saturating_sub(before.flush_calls),
    }
}

fn encode_worker_render_metrics(metrics: WorkerRenderMetrics) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(RENDER_METRICS_LEN);
    bytes.extend_from_slice(RENDER_METRICS_MAGIC);
    bytes.push(RENDER_METRICS_VERSION);
    bytes.push(u8::from(metrics.doc_reused));
    for value in [
        metrics.open_us,
        metrics.page_us,
        metrics.render_us,
        metrics.serialize_us,
        metrics.write_us,
        metrics.response_bytes,
        metrics.wire_bytes,
        metrics.write_calls,
        metrics.flush_calls,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn decode_worker_render_metrics(bytes: &[u8]) -> std::io::Result<WorkerRenderMetrics> {
    if bytes.len() != RENDER_METRICS_LEN
        || &bytes[..4] != RENDER_METRICS_MAGIC
        || bytes[4] != RENDER_METRICS_VERSION
        || bytes[5] > 1
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid PDF render metrics frame",
        ));
    }
    let doc_reused = bytes[5] != 0;
    let mut offset = 6;
    let mut next = || {
        let value = u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap());
        offset += 8;
        value
    };
    Ok(WorkerRenderMetrics {
        open_us: next(),
        page_us: next(),
        render_us: next(),
        doc_reused,
        serialize_us: next(),
        write_us: next(),
        response_bytes: next(),
        wire_bytes: next(),
        write_calls: next(),
        flush_calls: next(),
    })
}

fn render_critical_path_ms(worker: WorkerRenderMetrics, parent: ParentReadMetrics) -> f64 {
    let open_ms = worker.open_us as f64 / 1000.0;
    let page_ms = worker.page_us as f64 / 1000.0;
    let render_ms = worker.render_us as f64 / 1000.0;
    let serialize_ms = worker.serialize_us as f64 / 1000.0;
    let write_ms = worker.write_us as f64 / 1000.0;
    let read_ms = parent.read_us as f64 / 1000.0;
    open_ms + page_ms + render_ms + serialize_ms + write_ms.max(read_ms)
}

fn write_msg(w: &mut impl std::io::Write, data: &[u8]) -> std::io::Result<()> {
    let len = data.len() as u32;
    w.write_all(&len.to_le_bytes())?;
    w.write_all(data)?;
    w.flush()
}

fn read_msg(r: &mut impl std::io::Read) -> std::io::Result<Vec<u8>> {
    let mut len_buf = [0u8; 4];
    r.read_exact(&mut len_buf)?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > 512 * 1024 * 1024 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("message too large: {len} bytes"),
        ));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    Ok(buf)
}

/// パス + パスワードをバッファに書き込む (Enumerate / Render 共通)。
fn encode_path_and_password(buf: &mut Vec<u8>, path: &ResolvedReadPath, password: Option<&str>) {
    let path_lossy = path.as_path().to_string_lossy();
    let path_bytes = path_lossy.as_bytes();
    let pw_bytes = password.unwrap_or("").as_bytes();
    buf.extend_from_slice(&(path_bytes.len() as u16).to_le_bytes());
    buf.extend_from_slice(path_bytes);
    buf.extend_from_slice(&(pw_bytes.len() as u16).to_le_bytes());
    buf.extend_from_slice(pw_bytes);
}

fn encode_enumerate_request(
    path: &ResolvedReadPath,
    password: Option<&str>,
    options: EnumerateOptions,
) -> Vec<u8> {
    let mut buf = Vec::with_capacity(64);
    buf.push(MSG_ENUMERATE);
    encode_path_and_password(&mut buf, path, password);
    if options.want_direction {
        buf.push(1);
    }
    buf
}

fn encode_get_info_request(path: &ResolvedReadPath, password: Option<&str>) -> Vec<u8> {
    let mut buf = Vec::with_capacity(64);
    buf.push(MSG_GET_INFO);
    encode_path_and_password(&mut buf, path, password);
    buf
}

fn encode_page_sizes_request(path: &ResolvedReadPath, password: Option<&str>) -> Vec<u8> {
    let mut buf = Vec::with_capacity(64);
    buf.push(MSG_PAGE_SIZES);
    encode_path_and_password(&mut buf, path, password);
    buf
}

fn encode_analyze_page_request(
    path: &ResolvedReadPath,
    page_num: u32,
    password: Option<&str>,
) -> Vec<u8> {
    let mut buf = Vec::with_capacity(64);
    buf.push(MSG_ANALYZE_PAGE);
    let path_lossy = path.as_path().to_string_lossy();
    let path_bytes = path_lossy.as_bytes();
    let pw_bytes = password.unwrap_or("").as_bytes();
    buf.extend_from_slice(&(path_bytes.len() as u16).to_le_bytes());
    buf.extend_from_slice(path_bytes);
    buf.extend_from_slice(&page_num.to_le_bytes());
    buf.extend_from_slice(&(pw_bytes.len() as u16).to_le_bytes());
    buf.extend_from_slice(pw_bytes);
    buf
}

fn encode_open_request(path: &ResolvedReadPath, password: Option<&str>) -> Vec<u8> {
    let mut buf = Vec::with_capacity(64);
    buf.push(MSG_OPEN);
    encode_path_and_password(&mut buf, path, password);
    buf
}

fn encode_release_document_request(path: &ResolvedReadPath) -> Vec<u8> {
    let mut buf = vec![MSG_RELEASE_DOCUMENT];
    encode_path_and_password(&mut buf, path, None);
    buf
}

fn encode_render_request(
    path: &ResolvedReadPath,
    page_num: u32,
    target: PdfRenderTarget,
    password: Option<&str>,
    collect_metrics: bool,
) -> Vec<u8> {
    let mut buf = Vec::with_capacity(64);
    buf.push(match target {
        PdfRenderTarget::LongEdge(_) => MSG_RENDER,
        PdfRenderTarget::Display { .. } => MSG_DISPLAY_RENDER,
    });
    let path_lossy = path.as_path().to_string_lossy();
    let path_bytes = path_lossy.as_bytes();
    let pw_bytes = password.unwrap_or("").as_bytes();
    buf.extend_from_slice(&(path_bytes.len() as u16).to_le_bytes());
    buf.extend_from_slice(path_bytes);
    buf.extend_from_slice(&page_num.to_le_bytes());
    match target {
        PdfRenderTarget::LongEdge(target_px) => {
            buf.extend_from_slice(&target_px.to_le_bytes());
        }
        PdfRenderTarget::Display {
            viewport,
            swap_page_axes,
        } => {
            buf.extend_from_slice(&viewport.width_px.to_le_bytes());
            buf.extend_from_slice(&viewport.height_px.to_le_bytes());
            buf.push(viewport.fit_mode.protocol_tag());
            buf.push(u8::from(swap_page_axes));
        }
    }
    buf.extend_from_slice(&(pw_bytes.len() as u16).to_le_bytes());
    buf.extend_from_slice(pw_bytes);
    buf.push(u8::from(collect_metrics));
    buf
}

fn encode_shutdown_request() -> Vec<u8> {
    vec![MSG_SHUTDOWN]
}

/// パス + パスワードをペイロードからデコードし、残りスライスも返す。
fn decode_path_and_password(payload: &[u8]) -> std::io::Result<(PathBuf, Option<String>, &[u8])> {
    if payload.len() < 2 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "payload too short for path",
        ));
    }
    let path_len = u16::from_le_bytes([payload[0], payload[1]]) as usize;
    if payload.len() < 2 + path_len + 2 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "payload truncated",
        ));
    }
    let path_str = std::str::from_utf8(&payload[2..2 + path_len])
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let rest = &payload[2 + path_len..];
    let pw_len = u16::from_le_bytes([rest[0], rest[1]]) as usize;
    let password = if pw_len > 0 {
        Some(
            std::str::from_utf8(&rest[2..2 + pw_len])
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?
                .to_string(),
        )
    } else {
        None
    };
    let remaining = &rest[2 + pw_len..];
    Ok((PathBuf::from(path_str), password, remaining))
}

fn decode_display_render_target(after_path: &[u8]) -> std::io::Result<(PdfRenderTarget, &[u8])> {
    let viewport = PdfDisplayTarget {
        width_px: u32::from_le_bytes(after_path[4..8].try_into().unwrap()),
        height_px: u32::from_le_bytes(after_path[8..12].try_into().unwrap()),
        fit_mode: PdfDisplayFitMode::from_protocol_tag(after_path[12])?,
    };
    if after_path[13] > 1 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok((
        PdfRenderTarget::Display {
            viewport,
            swap_page_axes: after_path[13] == 1,
        },
        &after_path[14..],
    ))
}

fn decode_render_target(
    msg_type: u8,
    after_path: &[u8],
) -> std::io::Result<(PdfRenderTarget, &[u8])> {
    if msg_type == MSG_RENDER {
        let target_px = u32::from_le_bytes(after_path[4..8].try_into().unwrap());
        Ok((PdfRenderTarget::LongEdge(target_px), &after_path[8..]))
    } else {
        decode_display_render_target(after_path)
    }
}

fn decode_request(data: &[u8]) -> std::io::Result<DecodedRequest> {
    if data.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "empty request",
        ));
    }
    let msg_type = data[0];
    let payload = &data[1..];
    match msg_type {
        MSG_ENUMERATE => {
            let (path, password, remaining) = decode_path_and_password(payload)?;
            let want_direction = match remaining {
                [] | [0] => false,
                [1] => true,
                _ => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "invalid enumerate direction flag",
                    ));
                }
            };
            Ok(DecodedRequest::Enumerate {
                path,
                password,
                options: EnumerateOptions { want_direction },
            })
        }
        MSG_PAGE_SIZES => {
            let (path, password, _) = decode_path_and_password(payload)?;
            Ok(DecodedRequest::PageSizes { path, password })
        }
        MSG_RENDER | MSG_DISPLAY_RENDER => {
            // Render: [path][page_num(4B)][target fields][password]
            if payload.len() < 2 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "render request too short",
                ));
            }
            let path_len = u16::from_le_bytes([payload[0], payload[1]]) as usize;
            let target_len = if msg_type == MSG_RENDER { 4 } else { 10 };
            if payload.len() < 2 + path_len + 4 + target_len + 2 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "render request truncated",
                ));
            }
            let path_str = std::str::from_utf8(&payload[2..2 + path_len])
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
            let after_path = &payload[2 + path_len..];
            let page_num =
                u32::from_le_bytes([after_path[0], after_path[1], after_path[2], after_path[3]]);
            let (target, pw_payload) = decode_render_target(msg_type, after_path)?;
            let pw_len = u16::from_le_bytes([pw_payload[0], pw_payload[1]]) as usize;
            let password = if pw_len > 0 && pw_payload.len() >= 2 + pw_len {
                Some(
                    std::str::from_utf8(&pw_payload[2..2 + pw_len])
                        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?
                        .to_string(),
                )
            } else {
                None
            };
            let collect_metrics = match pw_payload.get(2 + pw_len).copied().unwrap_or(0) {
                0 => false,
                1 => true,
                _ => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "invalid render metrics flag",
                    ));
                }
            };
            Ok(DecodedRequest::Render {
                path: PathBuf::from(path_str),
                page_num,
                target,
                password,
                collect_metrics,
            })
        }
        MSG_SHUTDOWN => Ok(DecodedRequest::Shutdown),
        MSG_GET_INFO => {
            let (path, password, _) = decode_path_and_password(payload)?;
            Ok(DecodedRequest::GetInfo { path, password })
        }
        MSG_ANALYZE_PAGE => {
            if payload.len() < 2 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "analyze request too short",
                ));
            }
            let path_len = u16::from_le_bytes([payload[0], payload[1]]) as usize;
            if payload.len() < 2 + path_len + 4 + 2 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "analyze request truncated",
                ));
            }
            let path_str = std::str::from_utf8(&payload[2..2 + path_len])
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
            let rest = &payload[2 + path_len..];
            let page_num = u32::from_le_bytes(rest[..4].try_into().unwrap());
            let pw_len = u16::from_le_bytes(rest[4..6].try_into().unwrap()) as usize;
            if rest.len() < 6 + pw_len {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "analyze password truncated",
                ));
            }
            let password = if pw_len == 0 {
                None
            } else {
                Some(
                    std::str::from_utf8(&rest[6..6 + pw_len])
                        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?
                        .to_owned(),
                )
            };
            Ok(DecodedRequest::AnalyzePage {
                path: PathBuf::from(path_str),
                page_num,
                password,
            })
        }
        MSG_OPEN => {
            let (path, password, _) = decode_path_and_password(payload)?;
            Ok(DecodedRequest::Open { path, password })
        }
        MSG_RELEASE_DOCUMENT => {
            let (path, _, _) = decode_path_and_password(payload)?;
            Ok(DecodedRequest::ReleaseDocument { path })
        }
        _ => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("unknown message type: {msg_type}"),
        )),
    }
}

enum DecodedRequest {
    Enumerate {
        path: PathBuf,
        password: Option<String>,
        options: EnumerateOptions,
    },
    Render {
        path: PathBuf,
        page_num: u32,
        target: PdfRenderTarget,
        password: Option<String>,
        collect_metrics: bool,
    },
    GetInfo {
        path: PathBuf,
        password: Option<String>,
    },
    PageSizes {
        path: PathBuf,
        password: Option<String>,
    },
    AnalyzePage {
        path: PathBuf,
        page_num: u32,
        password: Option<String>,
    },
    Open {
        path: PathBuf,
        password: Option<String>,
    },
    ReleaseDocument {
        path: PathBuf,
    },
    Shutdown,
}

fn pdf_document_identity(
    request: &DecodedRequest,
    read_path: &ResolvedReadPath,
) -> Option<PdfDocumentIdentity> {
    let (path, password) = match request {
        DecodedRequest::Enumerate { path, password, .. }
        | DecodedRequest::GetInfo { path, password }
        | DecodedRequest::PageSizes { path, password }
        | DecodedRequest::Open { path, password } => (path, password),
        DecodedRequest::Render { path, password, .. }
        | DecodedRequest::AnalyzePage { path, password, .. } => (path, password),
        DecodedRequest::ReleaseDocument { .. } | DecodedRequest::Shutdown => return None,
    };
    if path.to_string_lossy() != read_path.as_path().to_string_lossy() {
        return None;
    }
    Some(PdfDocumentIdentity {
        path: read_path.clone(),
        password: password
            .as_deref()
            .map(|value| value.to_owned().into_boxed_str()),
    })
}

// -----------------------------------------------------------------------
// ワーカープロセス側 (--pdf-worker モード)
// -----------------------------------------------------------------------

/// `--pdf-worker` 引数で起動された場合に呼ばれる。
/// stdin からリクエストを読み、PDFium で処理し、stdout にレスポンスを書く。
/// stdin が閉じたら (メインプロセス終了) 自動終了する。
pub fn run_worker_process() {
    let dll_path = match ensure_dll_extracted() {
        Ok(p) => p.clone(),
        Err(e) => {
            eprintln!("pdf-worker: DLL extract failed: {e}");
            return;
        }
    };
    let dll_dir = match dll_path.parent() {
        Some(d) => d,
        None => {
            eprintln!("pdf-worker: cannot determine DLL directory");
            return;
        }
    };

    let bindings = match Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(
        dll_dir.to_str().unwrap_or(""),
    )) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("pdf-worker: PDFium binding failed: {e}");
            return;
        }
    };
    let pdfium = Pdfium::new(bindings);
    let mut document_cache = PdfDocumentCache::new(&pdfium);

    let mut stdin = std::io::stdin().lock();
    // std::io::stdout() は常に 1 KiB LineWriter を挟む。バイナリ内の最後の改行までを
    // 直接 inner へ出し、残りを buffer に置いて flush する実装なので、RGBA 中の改行数と
    // OS write 回数は同じではない。CountingWriter はこの公開 Write 境界の実測値を取る。
    let mut stdout = CountingWriter::new(std::io::stdout().lock());
    let data_dir = crate::data_dir::get();
    let ready = format!("{PDF_WORKER_READY_PREFIX}\n{}", data_dir.display());
    if let Err(error) = write_msg(&mut stdout, ready.as_bytes()) {
        eprintln!("pdf-worker: readiness write failed: {error}");
        return;
    }
    eprintln!(
        "pdf-worker: ready data_dir={} dll={}",
        data_dir.display(),
        dll_path.display()
    );

    loop {
        let msg = match read_msg(&mut stdin) {
            Ok(m) => m,
            Err(_) => break,
        };

        let req = match decode_request(&msg) {
            Ok(r) => r,
            Err(e) => {
                let _ = send_error(&mut stdout, &format!("decode error: {e}"));
                continue;
            }
        };

        match req {
            DecodedRequest::Enumerate {
                path,
                password,
                options,
            } => match ipc_enumerate(&mut document_cache, &path, password.as_deref(), options) {
                Ok(resp) => {
                    let _ = write_msg(&mut stdout, &resp);
                }
                Err(e) => {
                    let _ = send_error(&mut stdout, &e.to_string());
                }
            },
            DecodedRequest::PageSizes { path, password } => {
                match ipc_page_sizes(&mut document_cache, &path, password.as_deref()) {
                    Ok(resp) => {
                        let _ = write_msg(&mut stdout, &resp);
                    }
                    Err(e) => {
                        let _ = send_error(&mut stdout, &e.to_string());
                    }
                }
            }
            DecodedRequest::Render {
                path,
                page_num,
                target,
                password,
                collect_metrics,
            } => match ipc_render(
                &mut document_cache,
                &path,
                page_num,
                target,
                password.as_deref(),
            ) {
                Ok((resp, mut metrics)) => {
                    let before = stdout.snapshot();
                    let write_started = std::time::Instant::now();
                    let write_result = write_msg(&mut stdout, &resp);
                    let write_us = duration_us(write_started.elapsed());
                    let written = counter_delta(before, stdout.snapshot());
                    if write_result.is_err() {
                        break;
                    }
                    if collect_metrics {
                        metrics.write_us = write_us;
                        metrics.response_bytes = resp.len() as u64;
                        metrics.wire_bytes = written.bytes;
                        metrics.write_calls = written.write_calls;
                        metrics.flush_calls = written.flush_calls;
                        let metrics_frame = encode_worker_render_metrics(metrics);
                        if write_msg(&mut stdout, &metrics_frame).is_err() {
                            break;
                        }
                    }
                }
                Err(e) => {
                    let _ = send_error(&mut stdout, &e.to_string());
                }
            },
            DecodedRequest::GetInfo { path, password } => {
                match ipc_get_info(&mut document_cache, &path, password.as_deref()) {
                    Ok(resp) => {
                        let _ = write_msg(&mut stdout, &resp);
                    }
                    Err(e) => {
                        let _ = send_error(&mut stdout, &e.to_string());
                    }
                }
            }
            DecodedRequest::AnalyzePage {
                path,
                page_num,
                password,
            } => {
                match ipc_analyze_page(&mut document_cache, &path, page_num, password.as_deref()) {
                    Ok(resp) => {
                        let _ = write_msg(&mut stdout, &resp);
                    }
                    Err(e) => {
                        let _ = send_error(&mut stdout, &e.to_string());
                    }
                }
            }
            DecodedRequest::Open { path, password } => {
                match ipc_open(&mut document_cache, &path, password.as_deref()) {
                    Ok(resp) => {
                        let _ = write_msg(&mut stdout, &resp);
                    }
                    Err(e) => {
                        let _ = send_error(&mut stdout, &e.to_string());
                    }
                }
            }
            DecodedRequest::ReleaseDocument { path } => {
                document_cache.release_path(&path);
                let _ = write_msg(&mut stdout, &[STATUS_OK]);
            }
            DecodedRequest::Shutdown => break,
        }
    }
}

fn send_error(w: &mut impl std::io::Write, msg: &str) -> std::io::Result<()> {
    let mut buf = Vec::with_capacity(1 + msg.len());
    buf.push(STATUS_ERR);
    buf.extend_from_slice(msg.as_bytes());
    write_msg(w, &buf)
}

fn ipc_open(
    cache: &mut PdfDocumentCache<'_>,
    path: &Path,
    password: Option<&str>,
) -> std::io::Result<Vec<u8>> {
    cache.with_document(path, password, |_document, _key| Ok(()))?;
    Ok(vec![STATUS_OK])
}

/// core_enumerate の結果を IPC バイナリにシリアライズする。
fn ipc_enumerate(
    cache: &mut PdfDocumentCache<'_>,
    path: &Path,
    password: Option<&str>,
    options: EnumerateOptions,
) -> std::io::Result<Vec<u8>> {
    let pdfium = cache.pdfium;
    ipc_enumerate_with_direction_reader(cache, path, password, options, || {
        raw_pdf_viewer_direction(pdfium, path, password)
    })
}

fn ipc_enumerate_with_direction_reader(
    cache: &mut PdfDocumentCache<'_>,
    path: &Path,
    password: Option<&str>,
    options: EnumerateOptions,
    read_direction: impl FnOnce() -> std::io::Result<Option<PdfReadingDirection>>,
) -> std::io::Result<Vec<u8>> {
    let (entries, _) = cache.with_document(path, password, |document, key| {
        Ok(core_enumerate(document, key))
    })?;
    let direction = if options.want_direction {
        read_direction().unwrap_or_else(|error| {
            eprintln!("pdf-worker: viewer direction unavailable: {error}");
            None
        })
    } else {
        None
    };
    let count = entries.len() as u32;
    let mut buf = Vec::with_capacity(1 + 4 + entries.len() * 16);
    buf.push(STATUS_OK);
    buf.extend_from_slice(&count.to_le_bytes());
    for e in &entries {
        buf.extend_from_slice(&e.mtime.to_le_bytes());
        buf.extend_from_slice(&e.file_size.to_le_bytes());
    }
    buf.push(match direction {
        Some(PdfReadingDirection::L2R) => 1,
        Some(PdfReadingDirection::R2L) => 2,
        None => 0,
    });
    Ok(buf)
}

struct RawPdfDocument<'a> {
    bindings: &'a dyn PdfiumLibraryBindings,
    handle: FPDF_DOCUMENT,
}

impl Drop for RawPdfDocument<'_> {
    fn drop(&mut self) {
        self.bindings.FPDF_CloseDocument(self.handle);
    }
}

fn raw_pdf_viewer_direction(
    pdfium: &Pdfium,
    path: &Path,
    password: Option<&str>,
) -> std::io::Result<Option<PdfReadingDirection>> {
    let path_text = path.to_string_lossy();
    if path_text.contains('\0') || password.is_some_and(|value| value.contains('\0')) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "NUL in PDF path or password",
        ));
    }
    let bindings = pdfium.bindings();
    let handle = bindings.FPDF_LoadDocument(&path_text, password);
    if handle.is_null() {
        return Err(std::io::Error::other(format!(
            "PDF direction open failed (PDFium status {})",
            bindings.FPDF_GetLastError()
        )));
    }
    let document = RawPdfDocument { bindings, handle };
    let mut buffer = [0i8; 64];
    let len = bindings.FPDF_VIEWERREF_GetName(
        document.handle,
        "Direction",
        buffer.as_mut_ptr(),
        buffer.len() as _,
    ) as usize;
    if !(2..=64).contains(&len) {
        return Ok(None);
    }
    if buffer[len - 1] != 0 {
        return Ok(None);
    }
    let name: Vec<u8> = buffer[..len - 1].iter().map(|&byte| byte as u8).collect();
    Ok(parse_pdf_direction_name(std::str::from_utf8(&name).ok()))
}

fn parse_pdf_direction_name(name: Option<&str>) -> Option<PdfReadingDirection> {
    match name {
        Some("R2L") => Some(PdfReadingDirection::R2L),
        Some("L2R") => Some(PdfReadingDirection::L2R),
        _ => None,
    }
}

fn parse_epub_direction_name(name: &str) -> Option<PdfReadingDirection> {
    match name {
        "rtl" => Some(PdfReadingDirection::R2L),
        "ltr" => Some(PdfReadingDirection::L2R),
        _ => None,
    }
}

/// 全ページの用紙寸法 (points) を 1 往復で返す。
///
/// `FPDF_GetPageSizeByIndexF` はページを読み込まないので、134 ページでもレンダリング 1 枚
/// より安い。**寸法の比だけを見る**用途 (横長かどうか) に使い、編集座標には使わない。
///
/// 形式: `[status][count u32]([width f32][height f32]) * count`
fn ipc_page_sizes(
    cache: &mut PdfDocumentCache<'_>,
    path: &Path,
    password: Option<&str>,
) -> std::io::Result<Vec<u8>> {
    let (sizes, _) = cache.with_document(path, password, |document, _key| {
        document.pages().page_sizes().map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("page_sizes failed: {e:?}"),
            )
        })
    })?;
    let mut buf = Vec::with_capacity(1 + 4 + sizes.len() * 8);
    buf.push(STATUS_OK);
    buf.extend_from_slice(&(sizes.len() as u32).to_le_bytes());
    for size in &sizes {
        buf.extend_from_slice(&size.width().value.to_le_bytes());
        buf.extend_from_slice(&size.height().value.to_le_bytes());
    }
    Ok(buf)
}

/// PDF document metadata (Title / Author / Subject / Keywords) を取得する。
///
/// 全文検索インデクサが PDF のタイトル等を ingest するために使う (§16 step 17)。
/// pdfium-render の PdfDocument::metadata() で取れる 4 タグだけを抽出する。
/// v1 では他のタグ (Creator / Producer / *Date) は取らない (検索価値が低い)。
fn core_get_info(document: &PdfDocument<'_>) -> std::io::Result<PdfDocumentInfo> {
    use pdfium_render::prelude::PdfDocumentMetadataTagType;

    let metadata = document.metadata();
    let extract = |tag: PdfDocumentMetadataTagType| -> Option<String> {
        metadata.get(tag).and_then(|t| {
            let v = t.value().to_string();
            if v.is_empty() { None } else { Some(v) }
        })
    };
    Ok(PdfDocumentInfo {
        title: extract(PdfDocumentMetadataTagType::Title),
        author: extract(PdfDocumentMetadataTagType::Author),
        subject: extract(PdfDocumentMetadataTagType::Subject),
        keywords: extract(PdfDocumentMetadataTagType::Keywords),
    })
}

/// core_get_info の結果を IPC バイナリにシリアライズする。
/// フォーマット: [status][4B title_len][title_bytes][4B author_len][author_bytes]...×4
fn ipc_get_info(
    cache: &mut PdfDocumentCache<'_>,
    path: &Path,
    password: Option<&str>,
) -> std::io::Result<Vec<u8>> {
    let (info, _) = cache.with_document(path, password, |document, _| core_get_info(document))?;
    let mut buf = Vec::with_capacity(256);
    buf.push(STATUS_OK);
    for field in [&info.title, &info.author, &info.subject, &info.keywords] {
        let s = field.as_deref().unwrap_or("");
        let bytes = s.as_bytes();
        buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        buf.extend_from_slice(bytes);
    }
    Ok(buf)
}

/// core_render の結果を IPC バイナリ (RGBA ピクセル) にシリアライズする。
///
/// レスポンス: [status 1B][w 4B][h 4B][type_tag 1B][raster_w 4B][raster_h 4B]
/// [page_count 4B][page_width_points f32 4B][page_height_points f32 4B][rgba_pixels]
/// ピクセル開始オフセット = 30B。ページ box のポイント寸法は、thumbnail raster の
/// 整数丸めに依存しない表示レイアウト比を catalog へ残すために返す。
fn ipc_render(
    cache: &mut PdfDocumentCache<'_>,
    path: &Path,
    page_num: u32,
    target: PdfRenderTarget,
    password: Option<&str>,
) -> std::io::Result<(Vec<u8>, WorkerRenderMetrics)> {
    let (rendered, access) = cache.with_document(path, password, |document, _| {
        core_render_document(document, page_num, target)
    })?;
    let serialize_started = std::time::Instant::now();
    let rgba = rendered.image.to_rgba8();
    let w = rgba.width();
    let h = rgba.height();
    let pixels = rgba.as_raw();
    let mut buf = Vec::with_capacity(30 + pixels.len());
    buf.push(STATUS_OK);
    buf.extend_from_slice(&w.to_le_bytes());
    buf.extend_from_slice(&h.to_le_bytes());
    match rendered.content_type {
        PdfPageContentType::Vector => {
            buf.push(0);
            buf.extend_from_slice(&0u32.to_le_bytes());
            buf.extend_from_slice(&0u32.to_le_bytes());
        }
        PdfPageContentType::Raster { w: rw, h: rh } => {
            buf.push(1);
            buf.extend_from_slice(&rw.to_le_bytes());
            buf.extend_from_slice(&rh.to_le_bytes());
        }
    }
    buf.extend_from_slice(&rendered.page_count.to_le_bytes());
    buf.extend_from_slice(&rendered.page_size_points.width.to_le_bytes());
    buf.extend_from_slice(&rendered.page_size_points.height.to_le_bytes());
    buf.extend_from_slice(pixels);
    let serialize_us = duration_us(serialize_started.elapsed());
    Ok((
        buf,
        WorkerRenderMetrics {
            open_us: access.open_us,
            page_us: rendered.page_us,
            render_us: rendered.render_us,
            doc_reused: access.doc_reused,
            serialize_us,
            ..WorkerRenderMetrics::default()
        },
    ))
}

/// Render を行わず、AI canonical 判定に必要な page content と native raster 寸法だけ返す。
fn ipc_analyze_page(
    cache: &mut PdfDocumentCache<'_>,
    path: &Path,
    page_num: u32,
    password: Option<&str>,
) -> std::io::Result<Vec<u8>> {
    let (analysis, _) = cache.with_document(path, password, |document, _| {
        core_analyze_page(document, page_num)
    })?;
    let mut buf = Vec::with_capacity(14);
    buf.push(STATUS_OK);
    match analysis.content_type {
        PdfPageContentType::Vector => {
            buf.push(0);
            buf.extend_from_slice(&0u32.to_le_bytes());
            buf.extend_from_slice(&0u32.to_le_bytes());
        }
        PdfPageContentType::Raster { w, h } => {
            buf.push(1);
            buf.extend_from_slice(&w.to_le_bytes());
            buf.extend_from_slice(&h.to_le_bytes());
        }
    }
    buf.extend_from_slice(&analysis.page_count.to_le_bytes());
    Ok(buf)
}

fn core_analyze_page(
    document: &PdfDocument<'_>,
    page_num: u32,
) -> std::io::Result<PdfPageAnalysis> {
    let page_count = document.pages().len() as u32;
    let page = document
        .pages()
        .get(page_num as u16)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, format!("{e}")))?;
    Ok(PdfPageAnalysis {
        content_type: analyze_page_content(&page),
        page_count,
    })
}

struct CoreRenderOutput {
    image: image::DynamicImage,
    content_type: PdfPageContentType,
    page_count: u32,
    page_size_points: PdfPageSizePoints,
    page_us: u64,
    render_us: u64,
}

/// core_render に page_count 取得を追加した拡張版 (v1.0.0)。
fn core_render_document(
    document: &PdfDocument<'_>,
    page_num: u32,
    target: PdfRenderTarget,
) -> std::io::Result<CoreRenderOutput> {
    let page_started = std::time::Instant::now();
    let page_count = document.pages().len() as u32;
    let page = document
        .pages()
        .get(page_num as u16)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, format!("{e}")))?;
    let content_type = analyze_page_content(&page);
    let page_w = page.width().value;
    let page_h = page.height().value;
    let page_us = duration_us(page_started.elapsed());
    let target_px = resolve_render_target_long_edge(target, page_w, page_h, content_type);
    let (tw, th) = fit_to_target(page_w, page_h, target_px as f32);
    let render_config = PdfRenderConfig::new()
        .set_target_width(tw as i32)
        .set_maximum_height(th as i32);
    let render_started = std::time::Instant::now();
    let bitmap = page
        .render_with_config(&render_config)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, format!("{e}")))?;
    let render_us = duration_us(render_started.elapsed());
    Ok(CoreRenderOutput {
        image: bitmap.as_image(),
        content_type,
        page_count,
        page_size_points: PdfPageSizePoints {
            width: page_w,
            height: page_h,
        },
        page_us,
        render_us,
    })
}

// -----------------------------------------------------------------------
// ワーカープロセスプール (メインプロセス側)
// -----------------------------------------------------------------------
//
// 設計: 優先度キュー + ディスパッチャースレッド
//
// 従来は `Mutex<ProcessWorkerIo>` を共有して各リクエストが try_lock ポーリング
// する方式だったが、10ms ポーリングの隙間に新着スレッドが横取りする飢餓バグが
// あり、特定スレッドが秒単位で詰まることがあった。
//
// 新設計:
// - 共有 JobQueue (Mutex + Condvar) に Critical / Normal の 2 レベル優先度
// - 各 worker プロセスに専用ディスパッチャースレッドを置き、stdin/stdout を
//   スレッド内に閉じ込める (共有 Mutex 不要)
// - リクエスト側は Job を enqueue → `mpsc::Receiver` で応答待ち (途中で
//   cancel が立てば早期 bail)
// - worker スレッドは Condvar で起床し、Critical、HighNormal、Normal の順に
//   lane ごとの静的 cap の範囲で pop する。pop 時に cancel チェック、
//   セットされていれば IPC せず Err を送る。

struct ProcessWorkerIo {
    stdin: std::process::ChildStdin,
    stdout: std::io::BufReader<CountingReader<std::process::ChildStdout>>,
}

#[derive(Debug)]
struct ProcessResponse {
    bytes: Vec<u8>,
    parent_read: ParentReadMetrics,
    worker_render: Option<WorkerRenderMetrics>,
}

fn spawn_worker_process(
    exe_path: &Path,
    data_dir: &Path,
    worker_id: usize,
) -> std::io::Result<(Child, ProcessWorkerIo)> {
    let mut cmd = pdf_worker_command(exe_path, data_dir);
    let mut child = cmd.spawn()?;

    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::Other, "no stdin"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::Other, "no stdout"))?;
    if let Some(stderr) = child.stderr.take() {
        let pid = child.id();
        let _ = std::thread::Builder::new()
            .name(format!("pdf-worker-stderr-{worker_id}"))
            .spawn(move || {
                use std::io::BufRead as _;
                for line in std::io::BufReader::new(stderr).lines() {
                    match line {
                        Ok(line) => crate::logger::log(format!(
                            "pdf-pool: worker {worker_id} stderr pid={pid}: {line}"
                        )),
                        Err(error) => {
                            crate::logger::log(format!(
                                "pdf-pool: worker {worker_id} stderr read failed pid={pid}: {error}"
                            ));
                            break;
                        }
                    }
                }
            });
    }

    let io = ProcessWorkerIo {
        stdin,
        stdout: std::io::BufReader::new(CountingReader::new(stdout)),
    };
    await_worker_ready(child, io, data_dir, worker_id)
}

fn pdf_worker_command(exe_path: &Path, data_dir: &Path) -> Command {
    let mut cmd = Command::new(exe_path);
    cmd.arg(PDF_WORKER_ARG)
        .arg("--data-dir")
        .arg(data_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn await_worker_ready(
    mut child: Child,
    mut io: ProcessWorkerIo,
    data_dir: &Path,
    worker_id: usize,
) -> std::io::Result<(Child, ProcessWorkerIo)> {
    let expected_data_dir = data_dir.to_string_lossy().into_owned();
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let reader = std::thread::Builder::new()
        .name(format!("pdf-worker-ready-{worker_id}"))
        .spawn(move || {
            let result = read_msg(&mut io.stdout)
                .and_then(|message| validate_worker_ready(&message, &expected_data_dir));
            let _ = ready_tx.send((result, io));
        })
        .map_err(|error| {
            let _ = child.kill();
            let _ = child.wait();
            std::io::Error::other(format!("readiness thread spawn failed: {error}"))
        })?;

    match ready_rx.recv_timeout(PDF_WORKER_READY_TIMEOUT) {
        Ok((Ok(()), io)) => {
            let _ = reader.join();
            Ok((child, io))
        }
        Ok((Err(error), _io)) => {
            let status = terminate_failed_worker(&mut child);
            let _ = reader.join();
            Err(std::io::Error::new(
                error.kind(),
                format!("readiness failed ({status}): {error}"),
            ))
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            let status = terminate_failed_worker(&mut child);
            let _ = reader.join();
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!(
                    "readiness timed out after {} ms ({status})",
                    PDF_WORKER_READY_TIMEOUT.as_millis()
                ),
            ))
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            let status = terminate_failed_worker(&mut child);
            let _ = reader.join();
            Err(std::io::Error::other(format!(
                "readiness channel disconnected ({status})"
            )))
        }
    }
}

fn validate_worker_ready(message: &[u8], expected_data_dir: &str) -> std::io::Result<()> {
    let text = std::str::from_utf8(message)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let Some((prefix, actual_data_dir)) = text.split_once('\n') else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "missing readiness data directory",
        ));
    };
    if prefix != PDF_WORKER_READY_PREFIX {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("unexpected readiness protocol: {prefix}"),
        ));
    }
    if !actual_data_dir.eq_ignore_ascii_case(expected_data_dir) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "worker data_dir mismatch: expected={expected_data_dir}, actual={actual_data_dir}"
            ),
        ));
    }
    Ok(())
}

fn terminate_failed_worker(child: &mut Child) -> String {
    match child.try_wait() {
        Ok(Some(status)) => format!("exit_status={status}"),
        Ok(None) => {
            let _ = child.kill();
            match child.wait() {
                Ok(status) => format!("killed exit_status={status}"),
                Err(error) => format!("kill wait failed: {error}"),
            }
        }
        Err(error) => format!("status unavailable: {error}"),
    }
}

fn send_recv_io(io: &mut ProcessWorkerIo, request: &[u8]) -> std::io::Result<ProcessResponse> {
    write_msg(&mut io.stdin, request)?;
    let collect_metrics = render_request_collects_metrics(request);
    if collect_metrics {
        io.stdout.get_mut().begin_measurement();
    }
    let (bytes, mut parent_read) = if collect_metrics {
        let mut response_reader = CountingReader::new(&mut io.stdout);
        response_reader.begin_measurement();
        let bytes = read_msg(&mut response_reader);
        let metrics = response_reader.finish_measurement();
        match bytes {
            Ok(bytes) => (bytes, metrics),
            Err(error) => {
                let _ = io.stdout.get_mut().finish_measurement();
                return Err(error);
            }
        }
    } else {
        (read_msg(&mut io.stdout)?, ParentReadMetrics::default())
    };
    if collect_metrics {
        let pipe_read = io.stdout.get_mut().finish_measurement();
        parent_read.pipe_bytes = pipe_read.wire_bytes;
        parent_read.pipe_read_calls = pipe_read.read_calls;
    }
    let worker_render = if worker_metrics_frame_expected(collect_metrics, &bytes) {
        match read_msg(&mut io.stdout).and_then(|frame| decode_worker_render_metrics(&frame)) {
            Ok(metrics) => Some(metrics),
            Err(error) => {
                // 計装フレームの失敗で、既に受信済みの正常な画像を破棄しない。
                // pipe 自体が閉じた場合は次要求が通常の IPC error になり worker を隔離する。
                crate::logger::log(format!(
                    "pdf-pool: render metrics frame unavailable: {error}"
                ));
                None
            }
        }
    } else {
        None
    };
    Ok(ProcessResponse {
        bytes,
        parent_read,
        worker_render,
    })
}

fn worker_metrics_frame_expected(collect_metrics: bool, response: &[u8]) -> bool {
    collect_metrics && response.first() == Some(&STATUS_OK)
}

fn render_request_collects_metrics(request: &[u8]) -> bool {
    matches!(
        decode_request(request),
        Ok(DecodedRequest::Render {
            collect_metrics: true,
            ..
        })
    )
}

/// ディスパッチャースレッドに渡される 1 件のジョブ。
struct Job {
    request: Vec<u8>,
    document_identity: PdfDocumentIdentity,
    cancel: Option<Arc<AtomicBool>>,
    reply: mpsc::Sender<std::io::Result<ProcessResponse>>,
    priority: JobPriority,
    enqueued_at: std::time::Instant,
    /// perf 相関キー (存在すれば dispatch/cancel イベントに載せる)
    perf_key: Option<String>,
    /// Immutable request snapshot, or explicitly independent work.
    validity: PdfRenderValidity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenAdmissionDeferReason {
    Cap,
    HigherPriorityPending,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct OpenDeferredStats {
    pub(crate) critical_cap: u64,
    pub(crate) high_normal_cap: u64,
    pub(crate) high_normal_higher_priority_pending: u64,
    pub(crate) normal_cap: u64,
    pub(crate) normal_higher_priority_pending: u64,
}

impl OpenDeferredStats {
    fn record(&mut self, priority: JobPriority, reason: OpenAdmissionDeferReason) {
        let counter = match priority {
            JobPriority::Critical => {
                debug_assert_eq!(reason, OpenAdmissionDeferReason::Cap);
                &mut self.critical_cap
            }
            JobPriority::HighNormal => match reason {
                OpenAdmissionDeferReason::Cap => &mut self.high_normal_cap,
                OpenAdmissionDeferReason::HigherPriorityPending => {
                    &mut self.high_normal_higher_priority_pending
                }
            },
            JobPriority::Normal => match reason {
                OpenAdmissionDeferReason::Cap => &mut self.normal_cap,
                OpenAdmissionDeferReason::HigherPriorityPending => {
                    &mut self.normal_higher_priority_pending
                }
            },
        };
        *counter = counter.saturating_add(1);
    }

    fn add_assign(&mut self, other: Self) {
        self.critical_cap = self.critical_cap.saturating_add(other.critical_cap);
        self.high_normal_cap = self.high_normal_cap.saturating_add(other.high_normal_cap);
        self.high_normal_higher_priority_pending = self
            .high_normal_higher_priority_pending
            .saturating_add(other.high_normal_higher_priority_pending);
        self.normal_cap = self.normal_cap.saturating_add(other.normal_cap);
        self.normal_higher_priority_pending = self
            .normal_higher_priority_pending
            .saturating_add(other.normal_higher_priority_pending);
    }

    pub(crate) fn is_empty(self) -> bool {
        self == Self::default()
    }
}

struct JobQueue {
    critical: std::collections::VecDeque<Job>,
    /// 可視セルのサムネ render。Normal より先に pop され、Normal の開始上限を
    /// 使い切った後も HighNormal 自身の上限まで開始できる。
    high_normal: std::collections::VecDeque<Job>,
    normal: std::collections::VecDeque<Job>,
    /// A dispatcher drains its control FIFO before taking another document job.
    release_slots: Vec<std::collections::VecDeque<ReleaseDocumentRequest>>,
    /// 現在処理中の HighNormal + Normal ジョブ数。lane ごとの開始判定に使う。
    /// Critical はこのカウントに含めない (= 予約枠を消費しない)。
    normal_in_flight: usize,
    /// worker_id ごとに親が確認済みの保持文書。正しさ判定ではなく open admission 専用。
    worker_documents: Vec<Option<PdfDocumentIdentity>>,
    /// MSG_OPEN を送信済みで、まだ応答を受け取っていない要求数。
    open_in_flight: usize,
    /// Open admission で見送った判定を lane/reason 別に 1 秒 tick まで集約する。
    open_deferred_since_snapshot: OpenDeferredStats,
    /// 現在 IPC 実行中のワーカー数 (perf 用)
    workers_busy: usize,
    /// in-flight metadata: worker_id 別の IPC 開始時刻。`Some(t)` なら IPC 中。
    /// `pool_queue_snapshot` の age 計算に使う。worker_id は起動失敗した枠を詰めないため、
    /// 実際の起動数ではなく起動時に設定された数で確保する (out-of-order completion 対応)。
    in_flight_started_at: Vec<Option<std::time::Instant>>,
    /// Drop 時に true になり、ディスパッチャースレッドが cleanly 終了する
    shutdown: bool,
}

impl JobQueue {
    fn new(configured_pool_size: usize) -> Self {
        Self {
            critical: std::collections::VecDeque::new(),
            high_normal: std::collections::VecDeque::new(),
            normal: std::collections::VecDeque::new(),
            release_slots: (0..configured_pool_size)
                .map(|_| std::collections::VecDeque::new())
                .collect(),
            normal_in_flight: 0,
            worker_documents: vec![None; configured_pool_size],
            open_in_flight: 0,
            open_deferred_since_snapshot: OpenDeferredStats::default(),
            workers_busy: 0,
            in_flight_started_at: vec![None; configured_pool_size],
            shutdown: false,
        }
    }
}

struct PdfWorkerPool {
    queue: Arc<(Mutex<JobQueue>, Condvar)>,
    /// 起動したワーカープロセス (subprocess) の数
    worker_count: usize,
    worker_ids: Vec<usize>,
    /// ディスパッチャースレッド (Pool drop 時に join する)
    dispatcher_threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
    /// 各 worker_id の子プロセス Child の共有スロット。dispatcher が `take()` で
    /// 取り出して `wait()` する。Pool::Drop は in-flight 中の dispatcher 行きを
    /// 待たずに残ってる Child を `kill()` してアプリ終了を早める (A 案、2026-05)。
    worker_children: Vec<Arc<Mutex<Option<Child>>>>,
    maintenance_wake: Option<mpsc::SyncSender<()>>,
    maintenance_thread: Option<std::thread::JoinHandle<()>>,
}

/// PDFium worker child process count の既定値。
const DEFAULT_POOL_SIZE: usize = crate::settings::PDF_WORKER_COUNT_DEFAULT as usize;
/// Critical / HighNormal / Normal の各 lane に最低 1 枠を持てる正式サポート下限。
const MIN_POOL_SIZE: usize = crate::settings::PDF_WORKER_COUNT_MIN as usize;
/// 各 worker 枠の最大起動試行回数 (初回を含む)。時間窓ではなく回数で打ち切る。
const WORKER_STARTUP_ATTEMPTS_PER_SLOT: usize = 3;

/// 起動時に保存済み設定から 1 回だけ渡される pool size のスナップショット。
///
/// pool 自体は遅延初期化されるため、`PdfWorkerPool::start()` から Settings を読むと
/// PDF を初めて開いた時期によって設定反映タイミングが変わってしまう。static へ起動時に
/// 固定することで、変更は常に次回起動から有効になる。setter が呼ばれない bench 等は
/// 既定値で動く。
static CONFIGURED_POOL_SIZE: AtomicUsize = AtomicUsize::new(DEFAULT_POOL_SIZE);

pub(crate) fn set_configured_pool_size(pool_size: usize) {
    CONFIGURED_POOL_SIZE.store(pool_size, Ordering::Relaxed);
}

fn configured_pool_size() -> usize {
    CONFIGURED_POOL_SIZE.load(Ordering::Relaxed)
}

type PdfWorkerPoolInit = Result<PdfWorkerPool, PdfWorkerPoolStartupFailure>;

static POOL: OnceLock<PdfWorkerPoolInit> = OnceLock::new();
static EPUB_DOCUMENT_DELETE_GATE: OnceLock<(Mutex<HashSet<ResolvedReadPath>>, Condvar)> =
    OnceLock::new();

fn epub_document_delete_gate() -> &'static (Mutex<HashSet<ResolvedReadPath>>, Condvar) {
    EPUB_DOCUMENT_DELETE_GATE.get_or_init(|| (Mutex::new(HashSet::new()), Condvar::new()))
}

struct ReleaseDocumentRequest {
    path: ResolvedReadPath,
    reply: mpsc::Sender<std::io::Result<()>>,
}

fn enqueue_document_release(
    queue: &mut JobQueue,
    worker_id: usize,
    path: ResolvedReadPath,
) -> mpsc::Receiver<std::io::Result<()>> {
    let (reply, rx) = mpsc::channel();
    queue.release_slots[worker_id].push_back(ReleaseDocumentRequest { path, reply });
    rx
}

fn queue_fenced_document_releases(
    queue: &mut JobQueue,
    worker_ids: &[usize],
) -> Vec<mpsc::Receiver<std::io::Result<()>>> {
    let mut replies = Vec::new();
    for &worker_id in worker_ids {
        if let Some(document) = queue.worker_documents[worker_id].as_ref()
            && crate::mutation_fence::covers(document.path.as_path())
        {
            let path = document.path.clone();
            replies.push(enqueue_document_release(queue, worker_id, path));
        }
    }
    replies
}

/// Called after fence registration, on the filesystem operation's worker.
pub(crate) fn release_fenced_documents() {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    release_fenced_documents_with_pool(initialized_pool(), deadline);
}

fn release_fenced_documents_with_pool(pool: Option<&PdfWorkerPool>, deadline: std::time::Instant) {
    let Some(pool) = pool else {
        return;
    };
    let replies = {
        let (mutex, changed) = &*pool.queue;
        let mut queue = mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let replies = queue_fenced_document_releases(&mut queue, &pool.worker_ids);
        changed.notify_all();
        replies
    };
    for rx in replies {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        match rx.recv_timeout(remaining) {
            Ok(Ok(())) => {}
            Ok(Err(error)) => crate::logger::log(format!(
                "pdf-pool: mutation fence document release failed: {error}"
            )),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                crate::logger::log("pdf-pool: mutation fence document release timed out");
                break;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                crate::logger::log("pdf-pool: mutation fence document release disconnected")
            }
        }
    }
}

fn defer_queued_document_jobs(
    lane: &mut std::collections::VecDeque<Job>,
    path: &ResolvedReadPath,
) -> Vec<Job> {
    let mut deferred = Vec::new();
    let mut remaining = std::collections::VecDeque::new();
    while let Some(job) = lane.pop_front() {
        if job.document_identity.path == *path {
            deferred.push(job);
        } else {
            remaining.push_back(job);
        }
    }
    *lane = remaining;
    deferred
}

/// Blocks new IPC admission until the maintenance operation has finished or failed.
pub(crate) struct EpubDocumentDeleteGuard {
    path: ResolvedReadPath,
    queue: Option<Arc<(Mutex<JobQueue>, Condvar)>>,
    deferred: Vec<Job>,
    file_removed: bool,
}

impl EpubDocumentDeleteGuard {
    pub(crate) fn mark_file_removed(&mut self) {
        self.file_removed = true;
    }
}

impl Drop for EpubDocumentDeleteGuard {
    fn drop(&mut self) {
        let (gate, changed) = epub_document_delete_gate();
        let mut blocked = gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((mutex, changed)) = self.queue.as_deref() {
            let mut queue = mutex
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if self.file_removed {
                for job in self.deferred.drain(..) {
                    let _ = job.reply.send(Err(PdfReadError::NotConverted.into_io()));
                }
            } else {
                for job in self.deferred.drain(..).rev() {
                    match job.priority {
                        JobPriority::Critical => queue.critical.push_front(job),
                        JobPriority::HighNormal => queue.high_normal.push_front(job),
                        JobPriority::Normal => queue.normal.push_front(job),
                    }
                }
            }
            changed.notify_all();
        }
        blocked.remove(&self.path);
        changed.notify_all();
    }
}

pub(crate) fn release_epub_document_for_delete(
    path: &Path,
    deadline: std::time::Instant,
) -> Result<EpubDocumentDeleteGuard, String> {
    release_epub_document_for_delete_with_pool(path, deadline, initialized_pool())
}

#[cfg(test)]
pub(crate) fn block_epub_document_for_test(
    path: &Path,
    deadline: std::time::Instant,
) -> Result<EpubDocumentDeleteGuard, String> {
    release_epub_document_for_delete_with_pool(path, deadline, None)
}

fn release_epub_document_for_delete_with_pool(
    path: &Path,
    deadline: std::time::Instant,
    pool: Option<&PdfWorkerPool>,
) -> Result<EpubDocumentDeleteGuard, String> {
    let path = ResolvedReadPath::from_resolution(path.to_owned());
    let mut blocked = epub_document_delete_gate()
        .0
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !blocked.insert(path.clone()) {
        return Err("この本の削除はすでに進行中です".into());
    }
    // The global admission lock also orders a concurrent pool startup. If the pool
    // does not exist yet, its first caller cannot enqueue the old path until this
    // guard is released; workers started during deletion have no cached document.
    let Some(pool) = pool else {
        drop(blocked);
        return Ok(EpubDocumentDeleteGuard {
            path,
            queue: None,
            deferred: Vec::new(),
            file_removed: false,
        });
    };
    let mut replies = Vec::new();
    let deferred = {
        let (mutex, changed) = &*pool.queue;
        let mut queue = mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut deferred = defer_queued_document_jobs(&mut queue.critical, &path);
        deferred.extend(defer_queued_document_jobs(&mut queue.high_normal, &path));
        deferred.extend(defer_queued_document_jobs(&mut queue.normal, &path));
        for &worker_id in &pool.worker_ids {
            replies.push(enqueue_document_release(
                &mut queue,
                worker_id,
                path.clone(),
            ));
        }
        changed.notify_all();
        deferred
    };
    drop(blocked);
    let guard = EpubDocumentDeleteGuard {
        path,
        queue: Some(Arc::clone(&pool.queue)),
        deferred,
        file_removed: false,
    };
    for rx in replies {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Err("PDF の読み取りが終了せず、削除を中止しました".into());
        }
        match rx.recv_timeout(remaining) {
            Ok(Ok(())) => {}
            Ok(Err(error)) => return Err(format!("PDF の読み取りを解放できませんでした: {error}")),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                return Err("PDF の読み取りが終了せず、削除を中止しました".into());
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err("PDF の読み取りとの通信が切れたため、削除を中止しました".into());
            }
        }
    }
    Ok(guard)
}
static PDF_WORKER_NOTICE: Mutex<Option<PdfWorkerNotice>> = Mutex::new(None);

/// PDF worker pool の遅延初期化失敗を UI へ 1 回だけ渡す typed notice。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PdfWorkerNotice {
    pub(crate) ready_workers: usize,
    pub(crate) requested_workers: usize,
    pub(crate) minimum_workers: usize,
    pub(crate) last_error: String,
    pub(crate) logs_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PdfWorkerPoolStartupFailure {
    ready_workers: usize,
    requested_workers: usize,
    minimum_workers: usize,
    last_error: String,
    logs_dir: PathBuf,
}

impl PdfWorkerPoolStartupFailure {
    fn new(ready_workers: usize, requested_workers: usize, last_error: String) -> Self {
        Self {
            ready_workers,
            requested_workers,
            minimum_workers: MIN_POOL_SIZE,
            last_error,
            logs_dir: crate::data_dir::logs_dir(),
        }
    }

    fn notice(&self) -> PdfWorkerNotice {
        PdfWorkerNotice {
            ready_workers: self.ready_workers,
            requested_workers: self.requested_workers,
            minimum_workers: self.minimum_workers,
            last_error: self.last_error.clone(),
            logs_dir: self.logs_dir.clone(),
        }
    }
}

fn pdf_worker_pool_unavailable_error() -> std::io::Error {
    std::io::Error::other("PDF worker subsystem is unavailable; see the persistent notice and logs")
}

fn initialized_pool() -> Option<&'static PdfWorkerPool> {
    POOL.get().and_then(|result| result.as_ref().ok())
}

/// Encoded bytes stay paired with the resolved worker path at pool admission.
struct PdfPoolRequest<'a> {
    bytes: &'a [u8],
    read_path: &'a ResolvedReadPath,
}

impl<'a> PdfPoolRequest<'a> {
    fn new(bytes: &'a [u8], read_path: &'a ResolvedReadPath) -> Self {
        Self { bytes, read_path }
    }
}

/// `OnceLock<Result<..>>` を呼び出し側へ露出させず、既存の `execute()` の Err 契約を保つ。
/// 詳細理由は typed notice とログに載せ、通常 PDF open の Password 判定へは渡さない。
trait PdfWorkerPoolInitExt {
    fn execute(
        &self,
        request: PdfPoolRequest<'_>,
        cancel: Option<&Arc<AtomicBool>>,
        priority: JobPriority,
        perf_key: Option<String>,
        validity: PdfRenderValidity,
        cancel_policy: CancelWaitPolicy,
    ) -> std::io::Result<ProcessResponse>;
    fn workers_busy(&self) -> usize;
    fn worker_count(&self) -> usize;
}

impl PdfWorkerPoolInitExt for PdfWorkerPoolInit {
    fn execute(
        &self,
        request: PdfPoolRequest<'_>,
        cancel: Option<&Arc<AtomicBool>>,
        priority: JobPriority,
        perf_key: Option<String>,
        validity: PdfRenderValidity,
        cancel_policy: CancelWaitPolicy,
    ) -> std::io::Result<ProcessResponse> {
        match self {
            Ok(pool) => pool.execute(request, cancel, priority, perf_key, validity, cancel_policy),
            Err(_) => Err(pdf_worker_pool_unavailable_error()),
        }
    }

    fn workers_busy(&self) -> usize {
        self.as_ref().map_or(0, PdfWorkerPool::workers_busy)
    }

    fn worker_count(&self) -> usize {
        self.as_ref().map_or(0, |pool| pool.worker_count)
    }
}

fn get_pool() -> &'static PdfWorkerPoolInit {
    POOL.get_or_init(|| match PdfWorkerPool::start() {
        Ok(pool) => Ok(pool),
        Err(failure) => {
            crate::logger::log(format!(
                "pdf-pool: initialization failed ready={} requested={} minimum={} last_error={} logs={}",
                failure.ready_workers,
                failure.requested_workers,
                failure.minimum_workers,
                failure.last_error,
                failure.logs_dir.display()
            ));
            publish_worker_notice_to(&PDF_WORKER_NOTICE, failure.notice());
            Err(failure)
        }
    })
}

fn publish_worker_notice_to(slot: &Mutex<Option<PdfWorkerNotice>>, notice: PdfWorkerNotice) {
    let mut guard = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.is_none() {
        *guard = Some(notice);
    }
}

fn take_worker_notice_from(slot: &Mutex<Option<PdfWorkerNotice>>) -> Option<PdfWorkerNotice> {
    slot.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take()
}

/// App の update loop が poll する。取り出した notice は再送しない。
pub(crate) fn take_worker_notice() -> Option<PdfWorkerNotice> {
    take_worker_notice_from(&PDF_WORKER_NOTICE)
}

#[derive(Debug)]
struct WorkerSlotStartup<T> {
    ready: Vec<(usize, T)>,
    failures: Vec<WorkerSlotFailure>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorkerSlotFailure {
    error: String,
}

/// prerequisite が成功した場合だけ各枠を起動し、成功した枠は再試行しない。
/// starter を注入できるので、子プロセスなしで retry の回数と対象を検証できる。
fn attempt_worker_slots_after_prerequisite<P, T, F>(
    prerequisite: Result<P, String>,
    slot_count: usize,
    attempts_per_slot: usize,
    mut starter: F,
) -> Result<(P, WorkerSlotStartup<T>), String>
where
    F: FnMut(&P, usize, usize) -> Result<T, String>,
{
    let prerequisite = prerequisite?;
    let mut ready = Vec::with_capacity(slot_count);
    let mut failures = Vec::new();
    for worker_id in 0..slot_count {
        for attempt in 1..=attempts_per_slot {
            match starter(&prerequisite, worker_id, attempt) {
                Ok(worker) => {
                    ready.push((worker_id, worker));
                    break;
                }
                Err(error) => failures.push(WorkerSlotFailure { error }),
            }
        }
    }
    Ok((prerequisite, WorkerSlotStartup { ready, failures }))
}

/// 最低数を満たさない候補だけを drain し、呼び出し側の明示終了処理へ渡す。
fn terminate_if_underfilled<T, R, F>(
    workers: &mut Vec<T>,
    minimum_workers: usize,
    terminate: F,
) -> Option<Vec<R>>
where
    F: FnMut(T) -> R,
{
    if workers.len() >= minimum_workers {
        return None;
    }
    Some(workers.drain(..).map(terminate).collect())
}

fn promotion_matches(job: &Job, keys: &HashSet<String>, target: &PdfRenderValidity) -> bool {
    job.validity.matches_current(target)
        && job.perf_key.as_ref().is_some_and(|key| keys.contains(key))
}

fn promote_queued_jobs(
    queue: &Arc<(Mutex<JobQueue>, Condvar)>,
    keys: &HashSet<String>,
    target: &PdfRenderValidity,
    scope: PromoteScope,
) -> PromoteStats {
    if matches!(scope, PromoteScope::FullscreenCurrent)
        && !matches!(target, PdfRenderValidity::Unscoped)
    {
        return PromoteStats {
            not_found_keys: keys.len(),
            ..Default::default()
        };
    }
    if keys.is_empty() {
        return PromoteStats::default();
    }
    let (promoted_count, already_high, found_keys) = {
        let (mtx, cv) = &**queue;
        let mut q = mtx.lock().unwrap();

        // fullscreen 用では Critical の match も「すでに目標以上」と数える。
        // lane 自体は触らない (= Critical 予約ワーカーの意味論を変えない)。
        let mut found_keys: HashSet<String> = HashSet::new();
        let mut already_high = 0usize;
        if matches!(scope, PromoteScope::FullscreenCurrent) {
            for j in &q.critical {
                if promotion_matches(&j, keys, target) {
                    if let Some(k) = j.perf_key.as_ref() {
                        found_keys.insert(k.clone());
                    }
                    already_high += 1;
                }
            }
        }

        // (1) 既存 high_normal を「現可視 (match) / 旧可視 (= stale)」に分けて再構築する。
        // 同時に match を数える (= already_high) し found_keys にも記録。
        let mut current_high: std::collections::VecDeque<Job> =
            std::collections::VecDeque::with_capacity(q.high_normal.len());
        let mut stale_high: std::collections::VecDeque<Job> =
            std::collections::VecDeque::with_capacity(q.high_normal.len());
        while let Some(j) = q.high_normal.pop_front() {
            if promotion_matches(&j, keys, target) {
                if let Some(k) = j.perf_key.as_ref() {
                    found_keys.insert(k.clone());
                }
                already_high += 1;
                current_high.push_back(j);
            } else {
                stale_high.push_back(j);
            }
        }

        // (2) normal の single pass scan、match した Job を抜き出して priority 書き換え
        let mut promoted_jobs = Vec::new();
        let mut kept_normal = std::collections::VecDeque::with_capacity(q.normal.len());
        while let Some(mut j) = q.normal.pop_front() {
            if promotion_matches(&j, keys, target) {
                if let Some(k) = j.perf_key.as_ref() {
                    found_keys.insert(k.clone());
                }
                j.priority = JobPriority::HighNormal;
                promoted_jobs.push(j);
            } else {
                kept_normal.push_back(j);
            }
        }
        q.normal = kept_normal;
        let promoted_count = promoted_jobs.len();

        // (3) HighNormal lane を再構築: current → promoted (= 新規昇格、現可視) → stale
        // dispatcher の pop_front は current から取るので、現可視が最優先で処理される
        let mut new_high = current_high;
        for j in promoted_jobs.drain(..) {
            new_high.push_back(j);
        }
        for j in stale_high.drain(..) {
            new_high.push_back(j);
        }
        q.high_normal = new_high;

        cv.notify_all();
        (promoted_count, already_high, found_keys)
    };

    PromoteStats {
        promoted: promoted_count,
        already_high,
        not_found_keys: keys.len() - found_keys.len(),
    }
}

/// Mutex transfers exclusive job ownership to this maintenance pass.
fn drain_stale_jobs(queue: &Arc<(Mutex<JobQueue>, Condvar)>) -> Vec<Job> {
    let (lock, changed) = &**queue;
    let mut q = lock.lock().unwrap();
    let mut drained = Vec::new();
    let JobQueue {
        high_normal,
        normal,
        ..
    } = &mut *q;
    for lane in [high_normal, normal] {
        let mut kept = std::collections::VecDeque::with_capacity(lane.len());
        while let Some(job) = lane.pop_front() {
            if job.validity.is_stale() {
                drained.push(job);
            } else {
                kept.push_back(job);
            }
        }
        *lane = kept;
    }
    if !drained.is_empty() {
        changed.notify_all();
    }
    drained
}

fn reply_stale_jobs(jobs: Vec<Job>) {
    for job in jobs {
        if crate::perf::is_enabled() {
            crate::perf::event(
                "pdf",
                "pool_prune_stale_epoch",
                job.perf_key.as_deref(),
                0,
                &[
                    (
                        "waited_ms",
                        serde_json::Value::from(job.enqueued_at.elapsed().as_secs_f64() * 1000.0),
                    ),
                    (
                        "priority",
                        serde_json::Value::from(format!("{:?}", job.priority)),
                    ),
                ],
            );
        }
        let _ = job.reply.send(Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "viewer render request expired",
        )));
    }
}

fn run_epoch_maintenance(queue: Arc<(Mutex<JobQueue>, Condvar)>, wake: mpsc::Receiver<()>) {
    run_epoch_maintenance_observed(queue, wake, || {});
}

fn run_epoch_maintenance_observed(
    queue: Arc<(Mutex<JobQueue>, Condvar)>,
    wake: mpsc::Receiver<()>,
    mut before_sweep: impl FnMut(),
) {
    while wake.recv().is_ok() {
        before_sweep();
        reply_stale_jobs(drain_stale_jobs(&queue));
    }
}

impl PdfWorkerPool {
    fn start() -> Result<Self, PdfWorkerPoolStartupFailure> {
        let _memory = crate::perf::memory::span("pdf_pool_spawn");
        let configured_pool_size = configured_pool_size();
        let exe_path =
            std::env::current_exe().unwrap_or_else(|_| PathBuf::from("mimageviewer.exe"));
        let data_dir = crate::data_dir::get();
        crate::logger::log(format!(
            "pdf-pool: init begin exe={} data_dir={} requested_workers={configured_pool_size}",
            exe_path.display(),
            data_dir.display()
        ));
        let dll_result = ensure_dll_extracted()
            .map_err(|error| format!("PDFium DLL initialization failed: {error}"));
        match &dll_result {
            Ok(path) => {
                let size = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
                crate::logger::log(format!(
                    "pdf-pool: DLL ready path={} bytes={size}",
                    path.display()
                ));
            }
            Err(error) => {
                crate::logger::log(format!("pdf-pool: DLL initialization failed: {error}"));
            }
        }

        // 子プロセスを先に全部 spawn してから worker_count を確定させ、その値を
        // dispatcher スレッドに渡す (run_dispatcher が lane cap を計算するときに
        // 「実際に生きているワーカー数」を使う。失敗した枠だけを規定回数まで
        // 再試行し、成功済み child は pending_workers に保持する。
        let (_, startup) = attempt_worker_slots_after_prerequisite(
            dll_result,
            configured_pool_size,
            WORKER_STARTUP_ATTEMPTS_PER_SLOT,
            |_, worker_id, attempt| match spawn_worker_process(
                &exe_path,
                &data_dir,
                worker_id,
            ) {
                Ok((child, io)) => {
                    let pid = child.id();
                    crate::logger::log(format!(
                        "pdf-pool: worker {worker_id} ready attempt={attempt}/{} pid={pid} data_dir={}",
                        WORKER_STARTUP_ATTEMPTS_PER_SLOT,
                        data_dir.display()
                    ));
                    Ok((child, io))
                }
                Err(error) => {
                    crate::logger::log(format!(
                        "pdf-pool: worker {worker_id} startup failed stage=spawn_or_readiness attempt={attempt}/{} error={error}",
                        WORKER_STARTUP_ATTEMPTS_PER_SLOT
                    ));
                    Err(error.to_string())
                }
            },
        )
        .map_err(|last_error| {
            PdfWorkerPoolStartupFailure::new(0, configured_pool_size, last_error)
        })?;

        let last_error = startup
            .failures
            .last()
            .map(|failure| failure.error.clone())
            .unwrap_or_else(|| "no worker reached readiness".to_string());
        let mut pending_workers: Vec<(usize, Child, ProcessWorkerIo)> = startup
            .ready
            .into_iter()
            .map(|(worker_id, (child, io))| (worker_id, child, io))
            .collect();
        let worker_count = pending_workers.len();
        let worker_ids = pending_workers.iter().map(|(id, _, _)| *id).collect();

        if let Some(terminated) = terminate_if_underfilled(
            &mut pending_workers,
            MIN_POOL_SIZE,
            |(worker_id, mut child, _io)| {
                let pid = child.id();
                let status = terminate_failed_worker(&mut child);
                (worker_id, pid, status)
            },
        ) {
            for (worker_id, pid, status) in terminated {
                crate::logger::log(format!(
                    "pdf-pool: terminated ready worker {worker_id} pid={pid} after underfilled startup ({status})"
                ));
            }
            return Err(PdfWorkerPoolStartupFailure::new(
                worker_count,
                configured_pool_size,
                last_error,
            ));
        }

        crate::logger::log(format!(
            "pdf-pool: startup complete ready={worker_count} requested={configured_pool_size} minimum={MIN_POOL_SIZE}"
        ));

        let queue = Arc::new((
            Mutex::new(JobQueue::new(configured_pool_size)),
            Condvar::new(),
        ));

        let mut dispatcher_threads = Vec::with_capacity(worker_count);
        // 各 worker の Child を Arc<Mutex<Option<Child>>> で共有。dispatcher は
        // graceful shutdown 時に take して wait、Pool::Drop は in-flight 中の dispatcher を
        // 待たずに Child を直接 kill できる (A 案)。
        let mut worker_children: Vec<Arc<Mutex<Option<Child>>>> = Vec::with_capacity(worker_count);
        for (i, child, io) in pending_workers {
            let q = Arc::clone(&queue);
            let actual_workers = worker_count;
            let child_slot: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(Some(child)));
            worker_children.push(Arc::clone(&child_slot));
            let handle = std::thread::Builder::new()
                .name(format!("pdf-pool-{i}"))
                .spawn(move || run_dispatcher(i, actual_workers, q, child_slot, io))
                .expect("failed to spawn pdf-pool dispatcher thread");
            dispatcher_threads.push(handle);
        }

        let (maintenance_wake, wake_rx) = mpsc::sync_channel(1);
        let maintenance_queue = Arc::clone(&queue);
        let maintenance_started = std::thread::Builder::new()
            .name("pdf-pool-maintenance".into())
            .spawn(move || run_epoch_maintenance(maintenance_queue, wake_rx));
        let (maintenance_wake, maintenance_thread) = match maintenance_started {
            Ok(thread) => (Some(maintenance_wake), Some(thread)),
            Err(error) => {
                crate::logger::log(format!(
                    "pdf-pool: epoch maintenance startup failed: {error}"
                ));
                RENDER_EPOCH_MAINTENANCE_FAILED.store(true, Ordering::Release);
                // Pop-time validity remains authoritative; no retry or second worker.
                (None, None)
            }
        };

        Ok(PdfWorkerPool {
            maintenance_wake,
            maintenance_thread,
            queue,
            worker_count,
            worker_ids,
            dispatcher_threads: Mutex::new(dispatcher_threads),
            worker_children,
        })
    }

    /// 現在 IPC 実行中のワーカー数 (perf イベント用の snapshot)。
    fn workers_busy(&self) -> usize {
        self.queue.0.lock().map(|q| q.workers_busy).unwrap_or(0)
    }

    /// `keys` (= 現在 visible なサムネの `perf_key` 集合) と一致する Normal ジョブを
    /// HighNormal lane へ移し、**HighNormal lane 内も並び替え**て現可視 key を前方に寄せ、
    /// 旧 (stale) HighNormal を後方に押す。スクロール後に「prefetch として queue に
    /// 積まれたが今は可視」になったジョブを優先処理させるために App から呼ぶ。
    ///
    /// in-flight / completed のジョブは触らない (= 既に dispatcher が pop 済みで救えない)。
    /// Critical は触らない (= UI nav の即時応答経路を保護)。
    ///
    /// 戻り値で stats を返す。perf event の emit は呼び出し側が lock 外で行う。
    ///
    /// **Codex P2-1 対応**: 旧実装は単に Normal→HighNormal に移すだけで、HighNormal 内
    /// の順序を触らなかったため、スクロール前に可視だった古い HighNormal が頭に居て、
    /// 今可視の昇格 job が **後ろ** に並ぶ事象があった。修正後は HighNormal lane を
    /// 「現可視 → 旧可視」の順に再構築する。
    fn promote_to_high_normal_impl(
        &self,
        keys: &HashSet<String>,
        target: &PdfRenderValidity,
        scope: PromoteScope,
    ) -> PromoteStats {
        promote_queued_jobs(&self.queue, keys, target, scope)
    }

    fn execute(
        &self,
        request: PdfPoolRequest<'_>,
        cancel: Option<&Arc<AtomicBool>>,
        priority: JobPriority,
        perf_key: Option<String>,
        validity: PdfRenderValidity,
        cancel_policy: CancelWaitPolicy,
    ) -> std::io::Result<ProcessResponse> {
        let decoded = decode_request(request.bytes).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid PDF worker request",
            )
        })?;
        let document_identity =
            pdf_document_identity(&decoded, request.read_path).ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "PDF worker request has no document identity",
                )
            })?;

        if self.worker_count == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Other,
                "no pdf worker processes available",
            ));
        }

        let (reply_tx, reply_rx) = mpsc::channel();
        // perf_key を後段 (cancel 検出時の perf イベント) でも使うので clone
        let job = Job {
            request: request.bytes.to_vec(),
            document_identity,
            cancel: cancel.cloned(),
            reply: reply_tx,
            priority,
            enqueued_at: std::time::Instant::now(),
            perf_key: perf_key.clone(),
            validity,
        };

        // Job をキューに積んで worker を 1 つ起こす
        {
            let (gate, changed) = epub_document_delete_gate();
            let mut blocked = gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut waited_for_delete = false;
            while blocked.contains(&job.document_identity.path) {
                waited_for_delete = true;
                let (next, timeout) = changed
                    .wait_timeout(blocked, std::time::Duration::from_secs(15))
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                blocked = next;
                if timeout.timed_out() && blocked.contains(&job.document_identity.path) {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "EPUB cache deletion did not finish",
                    ));
                }
            }
            if waited_for_delete && !job.document_identity.path.as_path().is_file() {
                return Err(PdfReadError::NotConverted.into_io());
            }
            let (mtx, cv) = &*self.queue;
            let mut q = mtx.lock().unwrap();
            match priority {
                JobPriority::Critical => q.critical.push_back(job),
                JobPriority::HighNormal => q.high_normal.push_back(job),
                JobPriority::Normal => q.normal.push_back(job),
            }
            cv.notify_one();
        }

        // 応答を待つ。cancel フラグが途中で立った場合の挙動は `cancel_policy` で決まる:
        // - AbortOnCancel: 早期 bail し Err(Interrupted) を返す (dispatcher は IPC 結果が
        //   来たら reply.send で silently 捨てる)
        // - HarvestOnCancel: cancel が立っても reply を待ち続け、in-flight IPC があれば
        //   結果を harvest する。caller (= load_one_cached) が cache 保存に進めて、
        //   PDFium の処理結果を投資回収する
        wait_for_pool_reply(
            |timeout| reply_rx.recv_timeout(timeout),
            cancel,
            cancel_policy,
            perf_key.as_deref(),
        )
    }

    fn parse_enumerate_response(data: &[u8]) -> std::io::Result<PdfEnumerateResult> {
        if data.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "empty response",
            ));
        }
        if data[0] == STATUS_ERR {
            let msg = std::str::from_utf8(&data[1..]).unwrap_or("unknown error");
            return Err(std::io::Error::new(std::io::ErrorKind::Other, msg));
        }
        if data[0] != STATUS_OK || data.len() < 5 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid enumerate response",
            ));
        }
        let count = u32::from_le_bytes([data[1], data[2], data[3], data[4]]) as usize;
        let mut entries = Vec::with_capacity(count);
        let mut offset = 5;
        for i in 0..count {
            if offset + 16 > data.len() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "enumerate response truncated",
                ));
            }
            let mtime = i64::from_le_bytes(data[offset..offset + 8].try_into().unwrap());
            let file_size = u64::from_le_bytes(data[offset + 8..offset + 16].try_into().unwrap());
            entries.push(PdfPageEntry {
                page_num: i as u32,
                mtime,
                file_size,
            });
            offset += 16;
        }
        let direction = match data.get(offset) {
            Some(1) => Some(PdfReadingDirection::L2R),
            Some(2) => Some(PdfReadingDirection::R2L),
            Some(0) | None => None,
            _ => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "invalid PDF direction",
                ));
            }
        };
        Ok(PdfEnumerateResult {
            pages: entries,
            direction,
            stamp: None,
        })
    }

    /// `ipc_get_info` レスポンスを PdfDocumentInfo にデコード。
    /// フォーマット: [status][4B title_len][title_bytes][4B author_len][author_bytes]
    ///             [4B subject_len][subject_bytes][4B keywords_len][keywords_bytes]
    fn parse_page_sizes_response(data: &[u8]) -> std::io::Result<Vec<(f32, f32)>> {
        if data.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "empty response",
            ));
        }
        if data[0] == STATUS_ERR {
            let msg = std::str::from_utf8(&data[1..]).unwrap_or("unknown error");
            return Err(std::io::Error::other(msg));
        }
        if data[0] != STATUS_OK || data.len() < 5 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid page_sizes response",
            ));
        }
        let count = u32::from_le_bytes(data[1..5].try_into().unwrap()) as usize;
        // **要素数を信用して確保しない。**壊れた応答で 4 GiB を掴まないよう、
        // 実際に載っているバイト数と一致することを先に確かめる。
        if data.len() != 5 + count * 8 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "page_sizes truncated",
            ));
        }
        Ok((0..count)
            .map(|index| {
                let at = 5 + index * 8;
                (
                    f32::from_le_bytes(data[at..at + 4].try_into().unwrap()),
                    f32::from_le_bytes(data[at + 4..at + 8].try_into().unwrap()),
                )
            })
            .collect())
    }

    fn parse_get_info_response(data: &[u8]) -> std::io::Result<PdfDocumentInfo> {
        if data.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "empty response",
            ));
        }
        if data[0] == STATUS_ERR {
            let msg = std::str::from_utf8(&data[1..]).unwrap_or("unknown error");
            return Err(std::io::Error::new(std::io::ErrorKind::Other, msg));
        }
        if data[0] != STATUS_OK {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid get_info response",
            ));
        }
        let mut offset = 1;
        let read_field = |data: &[u8], offset: &mut usize| -> std::io::Result<Option<String>> {
            if *offset + 4 > data.len() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "get_info truncated",
                ));
            }
            let len = u32::from_le_bytes(data[*offset..*offset + 4].try_into().unwrap()) as usize;
            *offset += 4;
            if *offset + len > data.len() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "get_info field truncated",
                ));
            }
            let s = if len == 0 {
                None
            } else {
                let text = std::str::from_utf8(&data[*offset..*offset + len])
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                Some(text.to_string())
            };
            *offset += len;
            Ok(s)
        };
        let title = read_field(data, &mut offset)?;
        let author = read_field(data, &mut offset)?;
        let subject = read_field(data, &mut offset)?;
        let keywords = read_field(data, &mut offset)?;
        Ok(PdfDocumentInfo {
            title,
            author,
            subject,
            keywords,
        })
    }

    fn parse_render_response(data: &[u8]) -> std::io::Result<RenderResult> {
        if data.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "empty response",
            ));
        }
        if data[0] == STATUS_ERR {
            let msg = std::str::from_utf8(&data[1..]).unwrap_or("unknown error");
            return Err(std::io::Error::new(std::io::ErrorKind::Other, msg));
        }
        // [status 1B][w 4B][h 4B][type_tag 1B][raster_w 4B][raster_h 4B]
        // [page_count 4B][page_width_points f32 4B][page_height_points f32 4B][pixels...]
        // 全 30B のヘッダ。page box は thumbnail の丸め前レイアウト比を保持する。
        if data[0] != STATUS_OK || data.len() < 30 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid render response",
            ));
        }
        let w = u32::from_le_bytes([data[1], data[2], data[3], data[4]]);
        let h = u32::from_le_bytes([data[5], data[6], data[7], data[8]]);
        let type_tag = data[9];
        let raster_w = u32::from_le_bytes(data[10..14].try_into().unwrap());
        let raster_h = u32::from_le_bytes(data[14..18].try_into().unwrap());
        let page_count = u32::from_le_bytes(data[18..22].try_into().unwrap());
        let page_size_points = PdfPageSizePoints {
            width: f32::from_le_bytes(data[22..26].try_into().unwrap()),
            height: f32::from_le_bytes(data[26..30].try_into().unwrap()),
        };
        if !page_size_points.is_valid() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid PDF page box dimensions",
            ));
        }
        let content_type = if type_tag == 1 {
            PdfPageContentType::Raster {
                w: raster_w,
                h: raster_h,
            }
        } else {
            PdfPageContentType::Vector
        };
        let pixels = &data[30..];
        let expected = (w as usize) * (h as usize) * 4;
        if pixels.len() != expected {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "pixel data mismatch: expected {expected}, got {}",
                    pixels.len()
                ),
            ));
        }
        let img_buf = image::RgbaImage::from_raw(w, h, pixels.to_vec()).ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "failed to create RgbaImage",
            )
        })?;
        Ok(RenderResult {
            image: image::DynamicImage::ImageRgba8(img_buf),
            content_type,
            page_count,
            page_size_points,
        })
    }

    fn parse_analyze_page_response(data: &[u8]) -> std::io::Result<PdfPageAnalysis> {
        if data.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "empty response",
            ));
        }
        if data[0] == STATUS_ERR {
            let msg = std::str::from_utf8(&data[1..]).unwrap_or("unknown error");
            return Err(std::io::Error::new(std::io::ErrorKind::Other, msg));
        }
        if data[0] != STATUS_OK || data.len() != 14 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid analyze response",
            ));
        }
        let w = u32::from_le_bytes(data[2..6].try_into().unwrap());
        let h = u32::from_le_bytes(data[6..10].try_into().unwrap());
        let content_type = match data[1] {
            0 => PdfPageContentType::Vector,
            1 if w > 0 && h > 0 => PdfPageContentType::Raster { w, h },
            _ => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "invalid analyze content type",
                ));
            }
        };
        Ok(PdfPageAnalysis {
            content_type,
            page_count: u32::from_le_bytes(data[10..14].try_into().unwrap()),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NonCriticalLaneCaps {
    high_normal: usize,
    normal: usize,
}

/// 実際に起動できた worker 数と既存の Critical 予約設定だけから lane cap を決める。
/// 実行時の待ち時間や queue 圧力には適応させない。
fn non_critical_lane_caps(worker_count: usize, critical_reservation: bool) -> NonCriticalLaneCaps {
    let high_normal = if critical_reservation {
        worker_count.saturating_sub(1).max(1)
    } else {
        worker_count.max(1)
    };
    NonCriticalLaneCaps {
        high_normal,
        // HighNormal 用に 1 枠残す。正式 pool は 3 worker 以上だが、純関数の防御性と
        // 旧構成の回帰テスト用に 1-2 でも Normal を永久停止させない。
        normal: high_normal.saturating_sub(1).max(1),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OpenAdmissionCaps {
    /// Maximum number of concurrent document opens across all lanes.
    total: usize,
    /// Maximum share available to HighNormal and Normal; the remainder is Critical-only.
    non_critical: usize,
}

const OPEN_ADMISSION_CAPS: OpenAdmissionCaps = OpenAdmissionCaps {
    total: 3,
    non_critical: 2,
};

fn open_admission_caps() -> OpenAdmissionCaps {
    OPEN_ADMISSION_CAPS
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenAdmission {
    Admit,
    Defer,
}

fn decide_open_admission(
    priority: JobPriority,
    needs_open: bool,
    open_in_flight: usize,
    higher_priority_open_pending: bool,
    caps: OpenAdmissionCaps,
) -> OpenAdmission {
    if !needs_open {
        return OpenAdmission::Admit;
    }
    match priority {
        JobPriority::Critical if open_in_flight < caps.total => OpenAdmission::Admit,
        JobPriority::Critical => OpenAdmission::Defer,
        JobPriority::HighNormal | JobPriority::Normal
            if open_in_flight < caps.non_critical && !higher_priority_open_pending =>
        {
            OpenAdmission::Admit
        }
        JobPriority::HighNormal | JobPriority::Normal => OpenAdmission::Defer,
    }
}

fn document_needs_open(
    identity: &PdfDocumentIdentity,
    worker_document: Option<&PdfDocumentIdentity>,
) -> bool {
    worker_document != Some(identity)
}

fn document_open_pending_on_all_workers(
    identity: &PdfDocumentIdentity,
    worker_documents: &[Option<PdfDocumentIdentity>],
) -> bool {
    !worker_documents
        .iter()
        .flatten()
        .any(|worker_document| worker_document == identity)
}

fn higher_priority_open_pending(
    priority: JobPriority,
    critical: &std::collections::VecDeque<Job>,
    high_normal: &std::collections::VecDeque<Job>,
    worker_documents: &[Option<PdfDocumentIdentity>],
) -> bool {
    let lane_has_pending_open = |lane: &std::collections::VecDeque<Job>| {
        lane.iter().any(|job| {
            document_open_pending_on_all_workers(&job.document_identity, worker_documents)
        })
    };
    match priority {
        JobPriority::Critical => false,
        JobPriority::HighNormal => lane_has_pending_open(critical),
        JobPriority::Normal => {
            lane_has_pending_open(critical) || lane_has_pending_open(high_normal)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum WorkerDocumentUpdate {
    OpenSucceeded(PdfDocumentIdentity),
    OpenFailed,
    RequestTransportFailed,
    RequestStatusError,
}

fn update_worker_document(
    current: Option<PdfDocumentIdentity>,
    update: WorkerDocumentUpdate,
) -> Option<PdfDocumentIdentity> {
    match update {
        WorkerDocumentUpdate::OpenSucceeded(identity) => Some(identity),
        WorkerDocumentUpdate::OpenFailed | WorkerDocumentUpdate::RequestTransportFailed => None,
        WorkerDocumentUpdate::RequestStatusError => current,
    }
}

fn record_worker_open_result(
    queue: &mut JobQueue,
    worker_id: usize,
    identity: &PdfDocumentIdentity,
    open_ok: bool,
) {
    let update = if open_ok {
        WorkerDocumentUpdate::OpenSucceeded(identity.clone())
    } else {
        WorkerDocumentUpdate::OpenFailed
    };
    if let Some(slot) = queue.worker_documents.get_mut(worker_id) {
        *slot = update_worker_document(slot.take(), update);
    }
    if open_ok && crate::mutation_fence::covers(identity.path.as_path()) {
        // No waiter: the dispatcher releases this document after the current job.
        drop(enqueue_document_release(
            queue,
            worker_id,
            identity.path.clone(),
        ));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LaneDispatchCandidate {
    index: usize,
    needs_open: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LaneDispatchDecision {
    candidate: Option<LaneDispatchCandidate>,
    deferred: OpenDeferredStats,
}

fn decide_lane_dispatch(
    jobs: &std::collections::VecDeque<Job>,
    priority: JobPriority,
    worker_document: Option<&PdfDocumentIdentity>,
    open_in_flight: usize,
    higher_priority_open_pending: bool,
    caps: OpenAdmissionCaps,
) -> LaneDispatchDecision {
    let Some(head) = jobs.front() else {
        return LaneDispatchDecision::default();
    };
    let mut decision = LaneDispatchDecision::default();
    if decide_open_admission(
        priority,
        true,
        open_in_flight,
        higher_priority_open_pending,
        caps,
    ) == OpenAdmission::Admit
    {
        decision.candidate = Some(LaneDispatchCandidate {
            index: 0,
            needs_open: document_needs_open(&head.document_identity, worker_document),
        });
        return decision;
    }

    let cap_reached = match priority {
        JobPriority::Critical => open_in_flight >= caps.total,
        JobPriority::HighNormal | JobPriority::Normal => open_in_flight >= caps.non_critical,
    };
    let reason = if cap_reached {
        OpenAdmissionDeferReason::Cap
    } else {
        OpenAdmissionDeferReason::HigherPriorityPending
    };
    decision.deferred.record(priority, reason);

    let Some(worker_document) = worker_document else {
        return decision;
    };
    decision.candidate = jobs
        .iter()
        .position(|job| &job.document_identity == worker_document)
        .map(|index| LaneDispatchCandidate {
            index,
            needs_open: false,
        });
    decision
}

struct DispatchJob {
    job: Job,
    needs_open: bool,
    open_in_flight: usize,
}

fn mark_dispatch_started(q: &mut JobQueue, job: Job, needs_open: bool) -> DispatchJob {
    if matches!(job.priority, JobPriority::HighNormal | JobPriority::Normal) {
        q.normal_in_flight += 1;
    }
    q.workers_busy = q.workers_busy.saturating_add(1);
    if needs_open {
        q.open_in_flight += 1;
    }
    DispatchJob {
        job,
        needs_open,
        open_in_flight: q.open_in_flight,
    }
}

/// 現在の lane cap で開始可能な次の job を 1 件取り出す。
/// Critical は従来どおり cap の影響を受けない。
fn try_pop_dispatch_job(
    q: &mut JobQueue,
    worker_id: usize,
    lane_caps: NonCriticalLaneCaps,
    open_caps: OpenAdmissionCaps,
) -> Option<DispatchJob> {
    let worker_document = q.worker_documents.get(worker_id).cloned().flatten();

    let critical_decision = decide_lane_dispatch(
        &q.critical,
        JobPriority::Critical,
        worker_document.as_ref(),
        q.open_in_flight,
        false,
        open_caps,
    );
    q.open_deferred_since_snapshot
        .add_assign(critical_decision.deferred);
    if let Some(candidate) = critical_decision.candidate {
        let job = q.critical.remove(candidate.index).unwrap();
        return Some(mark_dispatch_started(q, job, candidate.needs_open));
    }

    if q.normal_in_flight < lane_caps.high_normal {
        let higher_pending = higher_priority_open_pending(
            JobPriority::HighNormal,
            &q.critical,
            &q.high_normal,
            &q.worker_documents,
        );
        let decision = decide_lane_dispatch(
            &q.high_normal,
            JobPriority::HighNormal,
            worker_document.as_ref(),
            q.open_in_flight,
            higher_pending,
            open_caps,
        );
        q.open_deferred_since_snapshot.add_assign(decision.deferred);
        if let Some(candidate) = decision.candidate {
            let job = q.high_normal.remove(candidate.index).unwrap();
            return Some(mark_dispatch_started(q, job, candidate.needs_open));
        }
    }

    if q.normal_in_flight < lane_caps.normal {
        let higher_pending = higher_priority_open_pending(
            JobPriority::Normal,
            &q.critical,
            &q.high_normal,
            &q.worker_documents,
        );
        let decision = decide_lane_dispatch(
            &q.normal,
            JobPriority::Normal,
            worker_document.as_ref(),
            q.open_in_flight,
            higher_pending,
            open_caps,
        );
        q.open_deferred_since_snapshot.add_assign(decision.deferred);
        if let Some(candidate) = decision.candidate {
            let job = q.normal.remove(candidate.index).unwrap();
            return Some(mark_dispatch_started(q, job, candidate.needs_open));
        }
    }

    None
}

fn queued_job_is_interrupted(job: &Job) -> bool {
    job.validity.is_stale()
        || job
            .cancel
            .as_ref()
            .is_some_and(|cancel| cancel.load(Ordering::Relaxed))
}

fn finish_dispatch_counts(q: &mut JobQueue, worker_id: usize, non_critical: bool) {
    q.workers_busy = q.workers_busy.saturating_sub(1);
    if non_critical {
        q.normal_in_flight = q.normal_in_flight.saturating_sub(1);
    }
    if let Some(slot) = q.in_flight_started_at.get_mut(worker_id) {
        *slot = None;
    }
}

/// Deterministic integration fixture: production queue ownership, selector,
/// dispatch admission, stale predicate and counter tail, without PDFium or I/O.
#[cfg(test)]
pub(crate) struct TestPdfQueue {
    queue: Arc<(Mutex<JobQueue>, Condvar)>,
    ipc_calls: usize,
}

#[cfg(test)]
pub(crate) struct TestPdfReply(mpsc::Receiver<std::io::Result<ProcessResponse>>);

#[cfg(test)]
impl TestPdfReply {
    pub(crate) fn recv(&self) -> std::io::Result<()> {
        self.0.recv().expect("fake PDF job must reply").map(|_| ())
    }

    pub(crate) fn try_recv(&self) -> Result<std::io::Result<()>, mpsc::TryRecvError> {
        self.0.try_recv().map(|reply| reply.map(|_| ()))
    }
}

#[cfg(test)]
impl TestPdfQueue {
    pub(crate) fn new() -> Self {
        Self {
            queue: Arc::new((Mutex::new(JobQueue::new(DEFAULT_POOL_SIZE)), Condvar::new())),
            ipc_calls: 0,
        }
    }

    pub(crate) fn enqueue(
        &self,
        key: &str,
        validity: PdfRenderValidity,
        priority: JobPriority,
    ) -> TestPdfReply {
        let (reply, rx) = mpsc::channel();
        let job = Job {
            request: Vec::new(),
            document_identity: PdfDocumentIdentity {
                path: ResolvedReadPath::from_resolution(PathBuf::from("same.pdf")),
                password: None,
            },
            cancel: None,
            reply,
            priority,
            enqueued_at: std::time::Instant::now(),
            perf_key: Some(key.into()),
            validity,
        };
        let mut q = self.queue.0.lock().unwrap();
        match priority {
            JobPriority::Critical => q.critical.push_back(job),
            JobPriority::HighNormal => q.high_normal.push_back(job),
            JobPriority::Normal => q.normal.push_back(job),
        }
        TestPdfReply(rx)
    }

    pub(crate) fn prune_stale(&self) {
        reply_stale_jobs(drain_stale_jobs(&self.queue));
    }

    pub(crate) fn complete_next(&mut self) -> bool {
        let dispatch = {
            let mut q = self.queue.0.lock().unwrap();
            try_pop_dispatch_job(
                &mut q,
                0,
                non_critical_lane_caps(DEFAULT_POOL_SIZE, true),
                open_admission_caps(),
            )
        };
        let Some(dispatch) = dispatch else {
            return false;
        };
        self.complete_dispatch(dispatch);
        true
    }

    fn complete_dispatch(&mut self, dispatch: DispatchJob) {
        let non_critical = dispatch.job.priority != JobPriority::Critical;
        let response = if queued_job_is_interrupted(&dispatch.job) {
            Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "viewer render request expired",
            ))
        } else {
            self.ipc_calls += 1;
            Ok(ProcessResponse {
                bytes: Vec::new(),
                parent_read: ParentReadMetrics::default(),
                worker_render: None,
            })
        };
        let mut q = self.queue.0.lock().unwrap();
        if dispatch.needs_open {
            q.open_in_flight -= 1;
        }
        finish_dispatch_counts(&mut q, 0, non_critical);
        self.queue.1.notify_all();
        drop(q);
        let _ = dispatch.job.reply.send(response);
    }
}

enum DispatcherWork {
    Document(DispatchJob),
    Release(ReleaseDocumentRequest),
}

fn try_pop_dispatch_work(
    queue: &mut JobQueue,
    worker_id: usize,
    worker_count: usize,
) -> Option<DispatcherWork> {
    if let Some(release) = queue.release_slots[worker_id].pop_front() {
        return Some(DispatcherWork::Release(release));
    }
    let lane_caps = non_critical_lane_caps(worker_count, critical_reservation_active());
    try_pop_dispatch_job(queue, worker_id, lane_caps, open_admission_caps())
        .map(DispatcherWork::Document)
}

/// ディスパッチャースレッドのメインループ。
///
/// キューを覗き込み、Critical > HighNormal > Normal の順に pop して IPC を実行する。
/// Critical 予約中は HighNormal を `worker_count - 1`、Normal を `worker_count - 2`
/// (どちらも最低 1) までに制限する。これにより Critical と HighNormal に各 1 枠を残す。
///
/// `worker_count` は `PdfWorkerPool::start()` が受理した実 worker 数
/// (3〜起動時に設定された数)。
/// cap の最低 1 clamp は 1-2 worker を正式受理するためではなく、純関数を防御的に保つ。
///
/// `shutdown` フラグが立つと、サブプロセスに shutdown メッセージを送って
/// 子プロセスの終了を待ち、スレッド自体も終了する。
fn run_dispatcher(
    worker_id: usize,
    worker_count: usize,
    queue: Arc<(Mutex<JobQueue>, Condvar)>,
    child_slot: Arc<Mutex<Option<Child>>>,
    mut io: ProcessWorkerIo,
) {
    // PID は冒頭で記録 (= Child を slot に居させたまま参照しない)。
    // child_slot は Pool::Drop が kill するために共有しているが、dispatcher 自身は
    // graceful shutdown 時にだけ take + wait する。
    let pid = child_slot
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|c| c.id()))
        .unwrap_or(0);

    loop {
        // ── キューから 1 件取る ──
        let work = {
            let (mtx, cv) = &*queue;
            let mut q = mtx.lock().unwrap();
            loop {
                if q.shutdown {
                    break None;
                }
                if let Some(work) = try_pop_dispatch_work(&mut q, worker_id, worker_count) {
                    break Some(work);
                }
                // 取れなかった → Condvar で寝る
                q = cv.wait(q).unwrap();
            }
        };

        let Some(work) = work else {
            // shutdown
            break;
        };
        let dispatch = match work {
            DispatcherWork::Document(dispatch) => dispatch,
            DispatcherWork::Release(release) => {
                let response =
                    send_recv_io(&mut io, &encode_release_document_request(&release.path));
                let outcome = match response {
                    Ok(response) if response.bytes.as_slice() == [STATUS_OK] => {
                        let (mutex, changed) = &*queue;
                        let mut q = mutex
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        if q.worker_documents[worker_id]
                            .as_ref()
                            .is_some_and(|document| document.path == release.path)
                        {
                            q.worker_documents[worker_id] = None;
                        }
                        changed.notify_all();
                        Ok(())
                    }
                    Ok(_) => Err(std::io::Error::other("PDF worker refused document release")),
                    Err(error) => Err(error),
                };
                let _ = release.reply.send(outcome);
                continue;
            }
        };
        let DispatchJob {
            job,
            needs_open,
            open_in_flight,
        } = dispatch;

        // HighNormal と Normal の両方が非 Critical in-flight 数を消費する
        let counts_against_non_critical_slots =
            matches!(job.priority, JobPriority::HighNormal | JobPriority::Normal);

        // ── cancel + epoch チェック (pop 後): どちらかが立っていれば IPC せず Err を送る ──
        let cancelled = job
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed));

        if queued_job_is_interrupted(&job) {
            if crate::perf::is_enabled() {
                let waited_ms = job.enqueued_at.elapsed().as_secs_f64() * 1000.0;
                let kind = if cancelled {
                    "pool_cancel_queued"
                } else {
                    "pool_stale_epoch_skip"
                };
                crate::perf::event(
                    "pdf",
                    kind,
                    job.perf_key.as_deref(),
                    0,
                    &[
                        ("waited_ms", serde_json::Value::from(waited_ms)),
                        ("pid", serde_json::Value::from(pid)),
                        (
                            "priority",
                            serde_json::Value::from(format!("{:?}", job.priority)),
                        ),
                        ("needs_open", serde_json::Value::from(needs_open)),
                    ],
                );
            }
            if needs_open {
                let (mtx, cv) = &*queue;
                let mut q = mtx.lock().unwrap();
                debug_assert!(q.open_in_flight > 0);
                q.open_in_flight = q.open_in_flight.saturating_sub(1);
                cv.notify_all();
            }
            let msg = if cancelled {
                "cancelled in queue"
            } else {
                "context epoch advanced"
            };
            let _ = job.reply.send(Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                msg,
            )));
        } else {
            // ── IPC 実行 ──
            if crate::perf::is_enabled() {
                let wait_ms = job.enqueued_at.elapsed().as_secs_f64() * 1000.0;
                crate::perf::event(
                    "pdf",
                    "pool_dispatch",
                    job.perf_key.as_deref(),
                    0,
                    &[
                        ("wait_ms", serde_json::Value::from(wait_ms)),
                        ("pid", serde_json::Value::from(pid)),
                        (
                            "priority",
                            serde_json::Value::from(format!("{:?}", job.priority)),
                        ),
                        ("needs_open", serde_json::Value::from(needs_open)),
                    ],
                );
            }
            // in-flight metadata の slot を set (= pool_queue_snapshot 用)
            {
                let (mtx, _cv) = &*queue;
                if let Ok(mut q) = mtx.lock()
                    && let Some(slot) = q.in_flight_started_at.get_mut(worker_id)
                {
                    *slot = Some(std::time::Instant::now());
                }
            }
            let (result, main_request_sent) = if needs_open {
                let open_started = std::time::Instant::now();
                let open_request = encode_open_request(
                    &job.document_identity.path,
                    job.document_identity.password.as_deref(),
                );
                let open_result = send_recv_io(&mut io, &open_request);
                let open_ms = open_started.elapsed().as_secs_f64() * 1000.0;
                let open_ok = matches!(
                    &open_result,
                    Ok(response) if response.bytes.as_slice() == [STATUS_OK]
                );
                {
                    let (mtx, cv) = &*queue;
                    let mut q = mtx.lock().unwrap();
                    record_worker_open_result(&mut q, worker_id, &job.document_identity, open_ok);
                    debug_assert!(q.open_in_flight > 0);
                    q.open_in_flight = q.open_in_flight.saturating_sub(1);
                    cv.notify_all();
                }
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "pdf",
                        "pool_open_request",
                        job.perf_key.as_deref(),
                        0,
                        &[
                            ("open_ms", serde_json::Value::from(open_ms)),
                            (
                                "priority",
                                serde_json::Value::from(format!("{:?}", job.priority)),
                            ),
                            ("pid", serde_json::Value::from(pid)),
                            ("open_in_flight", serde_json::Value::from(open_in_flight)),
                            ("ok", serde_json::Value::from(open_ok)),
                        ],
                    );
                }
                if !open_ok {
                    (open_result, false)
                } else {
                    (send_recv_io(&mut io, &job.request), true)
                }
            } else {
                (send_recv_io(&mut io, &job.request), true)
            };
            if main_request_sent {
                let update = match &result {
                    Err(_) => Some(WorkerDocumentUpdate::RequestTransportFailed),
                    Ok(response) if response.bytes.first() == Some(&STATUS_ERR) => {
                        Some(WorkerDocumentUpdate::RequestStatusError)
                    }
                    Ok(_) => None,
                };
                if let Some(update) = update {
                    let (mtx, _cv) = &*queue;
                    let mut q = mtx.lock().unwrap();
                    if let Some(slot) = q.worker_documents.get_mut(worker_id) {
                        *slot = update_worker_document(slot.take(), update);
                    }
                }
            }
            if main_request_sent
                && crate::perf::is_enabled()
                && let Ok(response) = &result
                && let Some(worker) = response.worker_render
                && !worker.doc_reused
            {
                crate::perf::event(
                    "pdf",
                    "pool_open_prediction_mismatch",
                    job.perf_key.as_deref(),
                    0,
                    &[
                        ("pid", serde_json::Value::from(pid)),
                        (
                            "priority",
                            serde_json::Value::from(format!("{:?}", job.priority)),
                        ),
                        ("needs_open", serde_json::Value::from(needs_open)),
                        ("expected_doc_reused", serde_json::Value::from(true)),
                        (
                            "worker_doc_reused",
                            serde_json::Value::from(worker.doc_reused),
                        ),
                    ],
                );
            }
            // reply 側 (requester) が既に recv_timeout で bail していると送信は失敗するが、
            // 無視してよい (結果は棄却されるだけで副作用なし)
            let _ = job.reply.send(result);
        }

        // ── 完了: カウンタ更新 + 他ワーカーを起こす ──
        {
            let (mtx, cv) = &*queue;
            let mut q = mtx.lock().unwrap();
            finish_dispatch_counts(&mut q, worker_id, counts_against_non_critical_slots);
            // 他ワーカーが Normal スロット待ちで寝ている可能性があるので notify_all。
            // (Critical が来た/Normal スロットが空いた、の両方ともこれで波及する)
            cv.notify_all();
        }

        let _ = worker_id; // 名前付きスレッド用の参考、未使用
    }

    // ── Shutdown パス ──
    crate::logger::log(format!(
        "pdf-pool: worker {worker_id} shutting down (pid={pid})"
    ));
    let _ = write_msg(&mut io.stdin, &encode_shutdown_request());
    // child slot から取り出して wait。Pool::Drop が先に kill していれば None になっており
    // wait はスキップ (= dispatcher 即終了)。
    if let Ok(mut guard) = child_slot.lock()
        && let Some(mut child) = guard.take()
    {
        let _ = child.wait();
    }
}

impl Drop for PdfWorkerPool {
    fn drop(&mut self) {
        self.maintenance_wake.take();
        // ディスパッチャースレッドに shutdown を通知
        {
            let (mtx, cv) = &*self.queue;
            if let Ok(mut q) = mtx.lock() {
                q.shutdown = true;
                cv.notify_all();
            }
        }
        // **A 案 (2026-05)**: dispatcher が IPC 中で blocked のまま shutdown 通知を
        // 拾えないケースがある (= 大 PDF render 中)。worker_children の Child を
        // 直接 kill して IPC の stdin/stdout pipe を close させ、blocked send_recv_io を
        // 強制 unblock する。これでアプリ終了の待ち時間が数秒 → 数十 ms に短縮。
        // dispatcher 側は graceful shutdown 時に slot から take → None なら wait skip する。
        for slot in self.worker_children.drain(..) {
            if let Ok(mut guard) = slot.lock()
                && let Some(mut child) = guard.take()
            {
                let pid = child.id();
                let _ = child.kill();
                // wait は短時間で済む (kill 直後の OS リソース回収)。zombie 回避。
                let _ = child.wait();
                crate::logger::log(format!("pdf-pool: killed worker pid={pid} on drop"));
            }
        }
        // 全スレッドを join (kill 後は pipe 切断で send_recv_io がすぐ Err で返り、
        // dispatcher が shutdown ループ末尾に到達して終了する)
        if let Some(maintenance) = self.maintenance_thread.take() {
            let _ = maintenance.join();
        }
        if let Ok(mut threads) = self.dispatcher_threads.lock() {
            for h in threads.drain(..) {
                let _ = h.join();
            }
        }
    }
}

// -----------------------------------------------------------------------
// フルスクリーン再レンダリング専用の in-process PDFium スレッド
// -----------------------------------------------------------------------

/// 初回 PDF ラスタライズで再現する表示倍率。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfDisplayFitMode {
    Page,
    Width,
    Height,
    Original,
}

impl PdfDisplayFitMode {
    fn protocol_tag(self) -> u8 {
        match self {
            Self::Page => 0,
            Self::Width => 1,
            Self::Height => 2,
            Self::Original => 3,
        }
    }

    fn from_protocol_tag(tag: u8) -> std::io::Result<Self> {
        match tag {
            0 => Ok(Self::Page),
            1 => Ok(Self::Width),
            2 => Ok(Self::Height),
            3 => Ok(Self::Original),
            _ => Err(std::io::ErrorKind::InvalidData.into()),
        }
    }
}

/// PDF の表示先を物理ピクセルで表した初回レンダターゲット。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PdfDisplayTarget {
    pub width_px: u32,
    pub height_px: u32,
    pub fit_mode: PdfDisplayFitMode,
}

impl PdfDisplayTarget {
    /// egui の論理 point と effective pixels-per-point から実ピクセルを得る。
    pub fn from_logical_size(
        width_points: f32,
        height_points: f32,
        pixels_per_point: f32,
        fit_mode: PdfDisplayFitMode,
    ) -> Self {
        let ppp = pixels_per_point.max(0.01);
        Self {
            width_px: (width_points.max(1.0) * ppp).ceil() as u32,
            height_px: (height_points.max(1.0) * ppp).ceil() as u32,
            fit_mode,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PdfRenderTarget {
    LongEdge(u32),
    Display {
        viewport: PdfDisplayTarget,
        swap_page_axes: bool,
    },
}

/// 丸め、フィルタ、1-frame のレイアウト差で等倍表示が眠くならないための余裕。
const PDF_DISPLAY_RENDER_HEADROOM: f32 = 1.10;
/// 100% 原寸 / no-downscale は raster 長辺が表示寸法にもなるため、従来の見え方と
/// サンプル密度を下げない最低値。raster native 上限はこの後に優先する。
pub(crate) const PDF_ORIGINAL_RENDER_MIN_LONG_PX: u32 = 4096;

/// PDF ページのコンテンツ種別。
/// ラスター画像のみで構成されるページ (スキャン PDF) と、
/// ベクター要素 (テキスト・パス等) を含むページを区別する。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfPageContentType {
    /// ベクター要素 (可視テキスト・パス・シェーディング等) を含む。
    Vector,
    /// ラスター画像のみ (OCR 透明テキストは無視)。原寸ピクセルサイズを保持。
    Raster { w: u32, h: u32 },
}

impl PdfPageContentType {
    pub fn native_long_edge(self) -> Option<u32> {
        match self {
            Self::Raster { w, h } => Some(w.max(h)),
            Self::Vector => None,
        }
    }
}

/// 表示先、ページ縦横比、回転、content type から初回レンダ長辺を決める。
pub fn display_render_long_edge(
    viewport: PdfDisplayTarget,
    page_w: f32,
    page_h: f32,
    swap_page_axes: bool,
    content_type: PdfPageContentType,
) -> u32 {
    resolve_render_target_long_edge(
        PdfRenderTarget::Display {
            viewport,
            swap_page_axes,
        },
        page_w,
        page_h,
        content_type,
    )
}

/// 表示 trim 後の bbox が分かっている場合に、見える領域の texel 密度から必要長辺を求める。
pub fn display_render_long_edge_for_content_bbox(
    viewport: PdfDisplayTarget,
    page_w: f32,
    page_h: f32,
    swap_page_axes: bool,
    content_type: PdfPageContentType,
    bbox_width: f32,
    bbox_height: f32,
) -> u32 {
    resolve_display_target_long_edge(
        viewport,
        page_w,
        page_h,
        swap_page_axes,
        content_type,
        Some((bbox_width, bbox_height)),
    )
}

/// fit 解像度をズーム倍率へ追従させ、GPU 上限と raster native 上限を適用する。
pub fn zoom_render_long_edge(base_px: u32, zoom: f32, native_cap: Option<u32>) -> u32 {
    let scaled = ((base_px.max(1) as f32) * zoom.max(0.01)).ceil() as u32;
    let mut target = scaled.clamp(PDF_RENDER_MIN_LONG_PX, PDF_RENDER_MAX_LONG_PX);
    if let Some(native_long) = native_cap {
        target = target.min(native_long.max(1));
    }
    target
}

/// Absolute full-page demand from resolved display geometry. Headroom, Original
/// floor and native cap are applied once, after geometry has used fixed metadata.
pub(crate) fn absolute_display_render_long_edge(
    required_long_edge_px: f32,
    original_floor: bool,
    content_type: PdfPageContentType,
) -> u32 {
    let required = if required_long_edge_px.is_finite() {
        required_long_edge_px.max(1.0)
    } else {
        1.0
    };
    let mut target = ((required * PDF_DISPLAY_RENDER_HEADROOM).ceil() as u32)
        .clamp(PDF_RENDER_MIN_LONG_PX, PDF_RENDER_MAX_LONG_PX);
    if original_floor {
        target = target.max(PDF_ORIGINAL_RENDER_MIN_LONG_PX);
    }
    if let Some(native_long) = content_type.native_long_edge() {
        target = target.min(native_long.max(1));
    }
    target
}

/// Raster PDF の AI 入力に使う本体 canonical 長辺。
/// native を絶対上限にしつつ、全 PDF render の 8192 上限も適用する。
pub fn canonical_pdf_raster_long_edge(content_type: PdfPageContentType) -> Option<u32> {
    let native_long = content_type.native_long_edge()?;
    Some(zoom_render_long_edge(native_long, 1.0, Some(native_long)))
}

/// Raster PDF の保存済み編集が基準にする、ページ固有の正準ラスタ寸法。
///
/// canonical render の要求長辺は 8192 上限を持つが、crop / annotation の保存座標は
/// `CanonicalPdfPage::Raster::native_dims` と同じ native pixel space を使う。
/// Vector は安定した native pixel space を持たないため `None` とする。
pub fn canonical_pdf_raster_dims(content_type: PdfPageContentType) -> Option<[u32; 2]> {
    canonical_pdf_raster_long_edge(content_type)?;
    match content_type {
        PdfPageContentType::Raster { w, h } if w > 0 && h > 0 => Some([w, h]),
        PdfPageContentType::Raster { .. } | PdfPageContentType::Vector => None,
    }
}

/// PDF page box のポイント寸法。thumbnail / display raster の target 丸めとは独立し、
/// ページ固有の正確な縦横比を表す。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PdfPageSizePoints {
    pub width: f32,
    pub height: f32,
}

impl PdfPageSizePoints {
    const CATALOG_UNITS_PER_POINT: f64 = 1000.0;

    fn is_valid(self) -> bool {
        self.width.is_finite() && self.height.is_finite() && self.width > 0.0 && self.height > 0.0
    }

    /// Catalog の INTEGER 列へ page box を 1/1000 point 単位で保存する。
    /// 単なる point 整数丸めでは thumbnail と同種の比率誤差を残すため固定小数点にする。
    pub fn catalog_layout_dims(self) -> Option<(u32, u32)> {
        if !self.is_valid() {
            return None;
        }
        let width = (f64::from(self.width) * Self::CATALOG_UNITS_PER_POINT).round();
        let height = (f64::from(self.height) * Self::CATALOG_UNITS_PER_POINT).round();
        if !(1.0..=f64::from(u32::MAX)).contains(&width)
            || !(1.0..=f64::from(u32::MAX)).contains(&height)
        {
            return None;
        }
        Some((width as u32, height as u32))
    }
}

/// PDF ページ render の結果一式 (v1.0.0)。
///
/// 従来は `(image, content_type)` のタプルだったが、PDF メタキャッシュ
/// (`catalog::CatalogDb::set_pdf_meta`) に `page_count` を投入するため、worker
/// から page_count も返すようにした。caller は `result.image` / `result.content_type`
/// で従来コードを置き換えるだけで OK。PDF context (= path.ends_with(".pdf")) の
/// caller は `result.page_count` を catalog DB へ書き込むことで C-thumb 経路でも
/// cache が温まる。
pub struct RenderResult {
    pub image: image::DynamicImage,
    pub content_type: PdfPageContentType,
    pub page_count: u32,
    pub page_size_points: PdfPageSizePoints,
}

/// Render せずに取得した PDF page の canonical 判定情報。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PdfPageAnalysis {
    pub content_type: PdfPageContentType,
    pub page_count: u32,
}

/// AI 入力用 PDF canonical renderer の型付き結果。
/// Vector は pixel を持たず、Raster だけが本体と同じ native-long-edge raster を持つ。
pub enum CanonicalPdfPage {
    Vector,
    Raster {
        image: image::DynamicImage,
        native_dims: [u32; 2],
        page_count: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfPageEntry {
    pub page_num: u32,
    pub mtime: i64,
    pub file_size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfReadingDirection {
    L2R,
    R2L,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct EnumerateOptions {
    /// Plain PDFs incur a second PDFium open only when this is true.
    pub want_direction: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfEnumerateResult {
    pub pages: Vec<PdfPageEntry>,
    pub direction: Option<PdfReadingDirection>,
    /// EPUB generation only. PDF keeps its existing page attributes.
    pub stamp: Option<DocumentStamp>,
}

impl From<Vec<PdfPageEntry>> for PdfEnumerateResult {
    fn from(pages: Vec<PdfPageEntry>) -> Self {
        Self {
            pages,
            direction: None,
            stamp: None,
        }
    }
}

impl std::iter::FromIterator<PdfPageEntry> for PdfEnumerateResult {
    fn from_iter<T: IntoIterator<Item = PdfPageEntry>>(iter: T) -> Self {
        Vec::from_iter(iter).into()
    }
}

/// PDF document metadata (§16 step 17)。全文検索インデクサが ingest する。
/// pdfium-render の `PdfDocument::metadata()` から 4 タグを抜き取ったもの。
#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct PdfDocumentInfo {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
}

#[cfg(test)]
static TEST_DOCUMENT_INFO: OnceLock<Mutex<HashMap<String, PdfDocumentInfo>>> = OnceLock::new();

#[cfg(test)]
pub(crate) struct TestDocumentInfoPin(String);

#[cfg(test)]
impl Drop for TestDocumentInfoPin {
    fn drop(&mut self) {
        TEST_DOCUMENT_INFO
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap()
            .remove(&self.0);
    }
}

#[cfg(test)]
pub(crate) fn pin_document_info_for_test(
    logical: &Path,
    info: PdfDocumentInfo,
) -> TestDocumentInfoPin {
    let key = epub_cache::src_key(logical);
    TEST_DOCUMENT_INFO
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .insert(key.clone(), info);
    TestDocumentInfoPin(key)
}

impl PdfDocumentInfo {
    /// 検索用テキストを 1 本の文字列にして返す (空白区切り、空フィールドは省略)。
    /// `search_norm::normalize_for_match` は呼ばない (呼び出し側で行う)。
    pub fn as_search_text(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if let Some(s) = self.title.as_deref() {
            if !s.is_empty() {
                parts.push(s);
            }
        }
        if let Some(s) = self.author.as_deref() {
            if !s.is_empty() {
                parts.push(s);
            }
        }
        if let Some(s) = self.subject.as_deref() {
            if !s.is_empty() {
                parts.push(s);
            }
        }
        if let Some(s) = self.keywords.as_deref() {
            if !s.is_empty() {
                parts.push(s);
            }
        }
        parts.join(" ")
    }
}

// -----------------------------------------------------------------------
// 公開 API — 同期版 (バックグラウンドスレッド用)
// -----------------------------------------------------------------------

/// PDF document info (Title / Author / Subject / Keywords) を取得する。
/// 全文検索インデクサ (`ingest_worker`) が PDF メタを ingest するときに呼ぶ (§16 step 17)。
///
/// worker プロセスプールへ IPC 経由で要求する。
pub fn get_document_info(
    pdf_path: &Path,
    password: Option<&str>,
) -> std::io::Result<PdfDocumentInfo> {
    #[cfg(test)]
    if let Some(info) = TEST_DOCUMENT_INFO
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .get(&epub_cache::src_key(pdf_path))
        .cloned()
    {
        return Ok(info);
    }
    let read = resolve_read_target(pdf_path).map_err(PdfReadError::into_io)?;
    let pool = get_pool();
    let req = encode_get_info_request(&read.read_path, password);
    let perf_key = crate::grid_item::pdf_file_perf_key(pdf_path);
    // get_document_info は indexer 経由の background なので Unscoped + AbortOnCancel
    let resp = pool.execute(
        PdfPoolRequest::new(&req, &read.read_path),
        None,
        JobPriority::Normal,
        Some(perf_key),
        PdfRenderValidity::Unscoped,
        CancelWaitPolicy::AbortOnCancel,
    )?;
    PdfWorkerPool::parse_get_info_response(&resp.bytes)
}

/// 全ページの用紙寸法 (points) を 1 往復で取る。
///
/// **ページの縦横比だけを見る用途に使う。**編集座標ではない。レンダリングもサムネイル
/// 生成も伴わないので、見開きの単独表示と横長分割の判定を、サムネイルカタログの有無から
/// 切り離せる (2026-08-26 の利用者報告: まだサムネイルの無い PDF では分割が黙って
/// 効かなかった)。
pub fn get_page_sizes(pdf_path: &Path, password: Option<&str>) -> std::io::Result<Vec<(f32, f32)>> {
    let read = resolve_read_target(pdf_path).map_err(PdfReadError::into_io)?;
    get_page_sizes_with_read_target(pdf_path, &read, password)
}

/// Agent metadata reads must not put the requested document path in pool logs.
/// Keep normal pool ownership, scheduling, and completion semantics; only omit
/// the optional diagnostic identity. The agent logs its own bounded tool result.
pub(crate) fn get_page_sizes_anonymous(
    pdf_path: &Path,
    password: Option<&str>,
) -> std::io::Result<Vec<(f32, f32)>> {
    let read = resolve_read_target(pdf_path).map_err(PdfReadError::into_io)?;
    get_page_sizes_with_diagnostics(&read, password, None)
}

/// Background-only page sizes using the target that validated the caller's
/// cache rows. Converted EPUBs must not be resolved a second time here.
pub fn get_page_sizes_with_read_target(
    pdf_path: &Path,
    read: &ReadTarget,
    password: Option<&str>,
) -> std::io::Result<Vec<(f32, f32)>> {
    get_page_sizes_with_diagnostics(
        read,
        password,
        Some(crate::grid_item::pdf_file_perf_key(pdf_path)),
    )
}

fn get_page_sizes_with_diagnostics(
    read: &ReadTarget,
    password: Option<&str>,
    perf_key: Option<String>,
) -> std::io::Result<Vec<(f32, f32)>> {
    #[cfg(test)]
    if PAGE_SIZES_TEST_EXECUTOR.with(|executor| executor.borrow().is_some()) {
        return request_page_sizes(read, password, perf_key, |request, key| {
            PAGE_SIZES_TEST_EXECUTOR
                .with(|executor| executor.borrow_mut().as_mut().unwrap()(request, key))
        });
    }
    #[cfg(test)]
    if remote_pdf_test_capture(read.read_path.as_path()).is_some() {
        let bytes =
            remote_pdf_test_run(|cache| ipc_page_sizes(cache, read.read_path.as_path(), password))?;
        return PdfWorkerPool::parse_page_sizes_response(&bytes);
    }
    request_page_sizes(read, password, perf_key, |request, perf_key| {
        // 背景処理。Unscoped (prune 対象外) + AbortOnCancel。
        get_pool()
            .execute(
                request,
                None,
                JobPriority::Normal,
                perf_key,
                PdfRenderValidity::Unscoped,
                CancelWaitPolicy::AbortOnCancel,
            )
            .map(|response| response.bytes)
    })
}

#[cfg(test)]
type PageSizesTestExecutor =
    Box<dyn for<'a> FnMut(PdfPoolRequest<'a>, Option<String>) -> std::io::Result<Vec<u8>>>;

#[cfg(test)]
thread_local! {
    // Per-test-thread substitution, restored on panic by the test's scope guard.
    static PAGE_SIZES_TEST_EXECUTOR: std::cell::RefCell<Option<PageSizesTestExecutor>> =
        const { std::cell::RefCell::new(None) };
}

fn request_page_sizes(
    read: &ReadTarget,
    password: Option<&str>,
    perf_key: Option<String>,
    execute: impl FnOnce(PdfPoolRequest<'_>, Option<String>) -> std::io::Result<Vec<u8>>,
) -> std::io::Result<Vec<(f32, f32)>> {
    let request = encode_page_sizes_request(&read.read_path, password);
    let response = execute(PdfPoolRequest::new(&request, &read.read_path), perf_key)?;
    PdfWorkerPool::parse_page_sizes_response(&response)
}

/// AI canonical loader が vector PDF を pixel 化する前に型付きで拒否するための解析 API。
/// PDFium 呼び出しは worker process pool 上で行う。
pub fn analyze_page_content_type(
    pdf_path: &Path,
    page_num: u32,
    password: Option<&str>,
    cancel: Option<Arc<AtomicBool>>,
) -> std::io::Result<PdfPageAnalysis> {
    let read = resolve_read_target(pdf_path).map_err(PdfReadError::into_io)?;
    #[cfg(test)]
    if remote_pdf_test_capture(read.read_path.as_path()).is_some() {
        let bytes = remote_pdf_test_run(|cache| {
            ipc_analyze_page(cache, read.read_path.as_path(), page_num, password)
        })?;
        return PdfWorkerPool::parse_analyze_page_response(&bytes);
    }
    let pool = get_pool();
    let req = encode_analyze_page_request(&read.read_path, page_num, password);
    let perf_key = crate::grid_item::pdf_page_perf_key(pdf_path, page_num);
    let resp = pool.execute(
        PdfPoolRequest::new(&req, &read.read_path),
        cancel.as_ref(),
        JobPriority::Normal,
        Some(perf_key),
        PdfRenderValidity::Unscoped,
        CancelWaitPolicy::AbortOnCancel,
    )?;
    PdfWorkerPool::parse_analyze_page_response(&resp.bytes)
}

/// Stable dimensions used only by conditional upscale selection. This performs
/// metadata work on the calling worker and never renders a replacement bitmap.
pub(crate) fn page_upscale_selection_dims(
    pdf_path: &Path,
    page_num: u32,
    password: Option<&str>,
    cancel: &Arc<AtomicBool>,
) -> Result<[u32; 2], String> {
    page_upscale_selection_dims_with_metadata(
        page_num,
        cancel,
        || analyze_page_content_type(pdf_path, page_num, password, Some(cancel.clone())),
        || get_page_sizes(pdf_path, password),
    )
}

fn page_upscale_selection_dims_with_metadata(
    page_num: u32,
    cancel: &AtomicBool,
    analyze: impl FnOnce() -> std::io::Result<PdfPageAnalysis>,
    get_sizes: impl FnOnce() -> std::io::Result<Vec<(f32, f32)>>,
) -> Result<[u32; 2], String> {
    let check_cancel = || {
        if cancel.load(Ordering::Acquire) {
            Err("PDF のモデル選択をキャンセルしました".to_owned())
        } else {
            Ok(())
        }
    };
    check_cancel()?;
    let analysis =
        analyze().map_err(|error| format!("PDF のページ情報を取得できません: {error}"))?;
    check_cancel()?;
    if let Some(dims) = canonical_pdf_raster_dims(analysis.content_type) {
        return Ok(dims);
    }
    let sizes =
        get_sizes().map_err(|error| format!("PDF のページ寸法を取得できません: {error}"))?;
    check_cancel()?;
    let points = sizes
        .get(page_num as usize)
        .map(|&(width, height)| PdfPageSizePoints { width, height });
    crate::ai::upscale_slots::canonical_pdf_selection_dims(analysis.content_type, points)
        .ok_or_else(|| "PDF のモデル選択用寸法を取得できません".to_owned())
}

pub fn enumerate_pages(
    pdf_path: &Path,
    password: Option<&str>,
) -> std::io::Result<Vec<PdfPageEntry>> {
    enumerate_pages_with_cancel(pdf_path, password, None)
}

/// `enumerate_pages` の cancel 対応版。`process_meta_only` のように、上位の
/// epoch / cancel 機構 (例: `thumb_loader::bump_catchup_epoch`) から呼ばれる経路で
/// 使う (Codex P3-2 対応)。`pool.execute` の cancel に伝搬する。
///
/// `cancel=None` だと旧 `enumerate_pages` と同等動作。バックグラウンドのキャッシュ
/// 作成等で使う。
pub fn enumerate_pages_with_cancel(
    pdf_path: &Path,
    password: Option<&str>,
    cancel: Option<Arc<AtomicBool>>,
) -> std::io::Result<Vec<PdfPageEntry>> {
    enumerate_pages_with_options(pdf_path, password, cancel, EnumerateOptions::default())
        .map(|result| result.pages)
}

/// Background-only enumeration. Direction is optional for PDFs and always comes
/// from the pinned generation row for EPUBs.
pub fn enumerate_pages_with_options(
    pdf_path: &Path,
    password: Option<&str>,
    cancel: Option<Arc<AtomicBool>>,
    options: EnumerateOptions,
) -> std::io::Result<PdfEnumerateResult> {
    let read = resolve_read_target(pdf_path).map_err(PdfReadError::into_io)?;
    enumerate_pages_with_read_target(pdf_path, &read, password, cancel, options)
}

/// Background-only (Normal) enumeration using the target already used for a cache lookup.
/// Foreground navigation preflight uses `enumerate_pages_for_navigation` instead.
pub fn enumerate_pages_with_read_target(
    pdf_path: &Path,
    read: &ReadTarget,
    password: Option<&str>,
    cancel: Option<Arc<AtomicBool>>,
    options: EnumerateOptions,
) -> std::io::Result<PdfEnumerateResult> {
    let worker_options = enumerate_worker_options(&read, options);
    let req = encode_enumerate_request(&read.read_path, password, worker_options);
    let perf_key = crate::grid_item::pdf_file_perf_key(pdf_path);
    // この API は background catch-up 等の経路なので Normal + Unscoped
    // + AbortOnCancel (enumerate は cheap、cache 保存ロジック無し)。
    let resp = execute_enumerate_request(
        PdfPoolRequest::new(&req, &read.read_path),
        cancel.as_ref(),
        JobPriority::Normal,
        Some(perf_key),
        PdfRenderValidity::Unscoped,
        CancelWaitPolicy::AbortOnCancel,
    )?;
    let mut result = PdfWorkerPool::parse_enumerate_response(&resp.bytes)?;
    display_enumerated_pages(&mut result, &read);
    Ok(result)
}

/// Read-only agent enumeration: omit source identities from pool diagnostics and
/// retain the caller's execution slot until in-flight IPC actually completes.
pub(crate) fn enumerate_pages_anonymous_with_read_target(
    _pdf_path: &Path,
    read: &ReadTarget,
    password: Option<&str>,
    cancel: Option<Arc<AtomicBool>>,
    options: EnumerateOptions,
) -> std::io::Result<PdfEnumerateResult> {
    let request = encode_enumerate_request(
        &read.read_path,
        password,
        enumerate_worker_options(read, options),
    );
    let response = execute_agent_pdf_request(
        PdfPoolRequest::new(&request, &read.read_path),
        cancel.as_ref(),
        true,
    )?;
    let mut result = PdfWorkerPool::parse_enumerate_response(&response.bytes)?;
    display_enumerated_pages(&mut result, read);
    Ok(result)
}

fn execute_agent_pdf_request(
    request: PdfPoolRequest<'_>,
    cancel: Option<&Arc<AtomicBool>>,
    enumerate: bool,
) -> std::io::Result<ProcessResponse> {
    #[cfg(test)]
    if AGENT_PDF_TEST_EXECUTOR.with(|slot| slot.borrow().is_some()) {
        return AGENT_PDF_TEST_EXECUTOR.with(|slot| {
            slot.borrow_mut().as_mut().unwrap()(
                request,
                cancel,
                None,
                CancelWaitPolicy::HarvestOnCancel,
            )
        });
    }
    if enumerate {
        execute_enumerate_request(
            request,
            cancel,
            JobPriority::Normal,
            None,
            PdfRenderValidity::Unscoped,
            CancelWaitPolicy::HarvestOnCancel,
        )
    } else {
        get_pool().execute(
            request,
            cancel,
            JobPriority::Normal,
            None,
            PdfRenderValidity::Unscoped,
            CancelWaitPolicy::HarvestOnCancel,
        )
    }
}

#[cfg(test)]
type AgentPdfTestExecutor = Box<
    dyn for<'a> FnMut(
        PdfPoolRequest<'a>,
        Option<&Arc<AtomicBool>>,
        Option<String>,
        CancelWaitPolicy,
    ) -> std::io::Result<ProcessResponse>,
>;

#[cfg(test)]
thread_local! {
    static AGENT_PDF_TEST_EXECUTOR: std::cell::RefCell<Option<AgentPdfTestExecutor>> =
        const { std::cell::RefCell::new(None) };
}

fn execute_enumerate_request(
    request: PdfPoolRequest<'_>,
    cancel: Option<&Arc<AtomicBool>>,
    priority: JobPriority,
    perf_key: Option<String>,
    validity: PdfRenderValidity,
    cancel_policy: CancelWaitPolicy,
) -> std::io::Result<ProcessResponse> {
    #[cfg(test)]
    {
        if let Some(directions) = remote_pdf_test_capture(request.read_path.as_path()) {
            let DecodedRequest::Enumerate {
                password, options, ..
            } = decode_request(request.bytes)?
            else {
                unreachable!("enumerate request only");
            };
            directions.lock().unwrap().push(options.want_direction);
            let bytes = remote_pdf_test_run(|cache| {
                ipc_enumerate(
                    cache,
                    request.read_path.as_path(),
                    password.as_deref(),
                    options,
                )
            })?;
            return Ok(ProcessResponse {
                bytes,
                parent_read: ParentReadMetrics::default(),
                worker_render: None,
            });
        }
        let pool = TEST_ENUMERATE_POOLS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .get(request.read_path.as_path())
            .cloned();
        if let Some(pool) = pool {
            return pool.execute(request, cancel, priority, perf_key, validity, cancel_policy);
        }
    }
    get_pool().execute(request, cancel, priority, perf_key, validity, cancel_policy)
}

#[cfg(test)]
static TEST_ENUMERATE_POOLS: OnceLock<Mutex<HashMap<PathBuf, Arc<PdfWorkerPool>>>> =
    OnceLock::new();

/// Uses the real enqueue/admission path with a test-owned queue and no child processes.
#[cfg(test)]
pub(crate) struct TestPdfEnumeratePool {
    path: PathBuf,
    pool: Arc<PdfWorkerPool>,
}

#[cfg(test)]
impl TestPdfEnumeratePool {
    pub(crate) fn new(path: &Path) -> Self {
        let pool = Arc::new(PdfWorkerPool {
            queue: Arc::new((Mutex::new(JobQueue::new(DEFAULT_POOL_SIZE)), Condvar::new())),
            worker_count: DEFAULT_POOL_SIZE,
            worker_ids: (0..DEFAULT_POOL_SIZE).collect(),
            dispatcher_threads: Mutex::new(Vec::new()),
            worker_children: Vec::new(),
            maintenance_wake: None,
            maintenance_thread: None,
        });
        TEST_ENUMERATE_POOLS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .insert(path.to_path_buf(), Arc::clone(&pool));
        Self {
            path: path.to_path_buf(),
            pool,
        }
    }

    pub(crate) fn take(&self) -> TestPdfEnumerateJob {
        self.take_with_context("PDF enumerate test")
    }

    pub(crate) fn take_with_context(&self, context: &str) -> TestPdfEnumerateJob {
        let mut q = self.pool.queue.0.lock().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Some(job) = q
                .critical
                .pop_front()
                .or_else(|| q.high_normal.pop_front())
                .or_else(|| q.normal.pop_front())
            {
                return TestPdfEnumerateJob(job);
            }
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            assert!(
                !remaining.is_zero(),
                "{context}: enumeration did not enqueue"
            );
            q = self.pool.queue.1.wait_timeout(q, remaining).unwrap().0;
        }
    }
}

#[cfg(test)]
impl Drop for TestPdfEnumeratePool {
    fn drop(&mut self) {
        TEST_ENUMERATE_POOLS
            .get()
            .unwrap()
            .lock()
            .unwrap()
            .remove(&self.path);
    }
}

#[cfg(test)]
pub(crate) struct TestPdfEnumerateJob(Job);

#[cfg(test)]
impl TestPdfEnumerateJob {
    pub(crate) fn priority(&self) -> JobPriority {
        self.0.priority
    }
    pub(crate) fn cancelled(&self) -> bool {
        queued_job_is_interrupted(&self.0)
    }
    pub(crate) fn complete(self, pages: u32) {
        let mut bytes = vec![STATUS_OK];
        bytes.extend_from_slice(&pages.to_le_bytes());
        bytes.resize(5 + pages as usize * 16, 0);
        let _ = self.0.reply.send(Ok(ProcessResponse {
            bytes,
            parent_read: ParentReadMetrics::default(),
            worker_render: None,
        }));
    }
    pub(crate) fn fail(self, error: PdfReadError) {
        let _ = self.0.reply.send(Err(error.into_io()));
    }
}

/// Blocks on the PDF worker pool. Call from a converter/background thread only.
/// The reservation identifies the physical `.part` and deliberately bypasses
/// logical EPUB resolution. A bare path cannot enter this API.
pub fn verify_converted_pdf(
    output: &epub_cache::ReservedOutput,
    expected_pages: usize,
) -> Result<(), crate::epub_convert::EpubConvertError> {
    verify_converted_pdf_with_cancel(output, expected_pages, None)
}

fn display_enumerated_pages(result: &mut PdfEnumerateResult, target: &ReadTarget) {
    if matches!(&target.stamp, DocumentStamp::Generation { .. }) {
        result.direction = target.epub_direction;
        result.stamp = Some(target.stamp.clone());
    }
    if let Some(source) = target.display_source_state {
        const FILETIME_UNIX_EPOCH: u64 = 116_444_736_000_000_000;
        let mtime = (source.mtime_ticks.saturating_sub(FILETIME_UNIX_EPOCH) / 10_000_000) as i64;
        for page in &mut result.pages {
            page.mtime = mtime;
            page.file_size = source.size;
        }
    }
}

fn enumerate_worker_options(target: &ReadTarget, requested: EnumerateOptions) -> EnumerateOptions {
    EnumerateOptions {
        want_direction: requested.want_direction
            && !matches!(&target.stamp, DocumentStamp::Generation { .. }),
    }
}

pub(crate) fn verify_converted_pdf_with_cancel(
    output: &epub_cache::ReservedOutput,
    expected_pages: usize,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<(), crate::epub_convert::EpubConvertError> {
    let read_path = ResolvedReadPath::physical_converter_output(output);
    verify_converter_pdf_with_cancel(read_path, expected_pages, cancel)
}

pub(crate) fn verify_sibling_pdf_with_cancel(
    output: &crate::epub_convert::SiblingOutput,
    expected_pages: usize,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<(), crate::epub_convert::EpubConvertError> {
    let read_path = ResolvedReadPath::physical_sibling_output(output);
    verify_converter_pdf_with_cancel(read_path, expected_pages, cancel)
}

fn verify_converter_pdf_with_cancel(
    read_path: ResolvedReadPath,
    expected_pages: usize,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<(), crate::epub_convert::EpubConvertError> {
    let request = encode_enumerate_request(&read_path, None, EnumerateOptions::default());
    let response = get_pool()
        .execute(
            PdfPoolRequest::new(&request, &read_path),
            cancel.as_ref(),
            JobPriority::Normal,
            None,
            PdfRenderValidity::Unscoped,
            CancelWaitPolicy::AbortOnCancel,
        )
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::Interrupted
                && cancel
                    .as_ref()
                    .is_some_and(|flag| flag.load(Ordering::Acquire))
            {
                crate::epub_convert::EpubConvertError::Cancelled
            } else {
                crate::epub_convert::EpubConvertError::Io(error)
            }
        })?;
    let result = PdfWorkerPool::parse_enumerate_response(&response.bytes)
        .map_err(|_| crate::epub_convert::EpubConvertError::InvalidPdf)?;
    if result.pages.len() != expected_pages || expected_pages == 0 {
        return Err(crate::epub_convert::EpubConvertError::InvalidPdf);
    }
    Ok(())
}

pub fn render_page(
    pdf_path: &Path,
    page_num: u32,
    target_px: u32,
    password: Option<&str>,
    cancel: Option<Arc<AtomicBool>>,
    priority: JobPriority,
    // Inherit the UI snapshot; independent work is explicit Unscoped.
    validity: PdfRenderValidity,
    // cancel 時に in-flight IPC を harvest するかどうか。
    // thumbnail PDF render の cache-savable 経路と agent の枠保持は
    // `HarvestOnCancel`。詳細は `CancelWaitPolicy` の doc コメント参照。
    cancel_policy: CancelWaitPolicy,
) -> std::io::Result<RenderResult> {
    render_page_target(
        pdf_path,
        page_num,
        PdfRenderTarget::LongEdge(target_px),
        password,
        cancel,
        priority,
        validity,
        cancel_policy,
    )
}

/// Render precisely one agent-requested PDF page, without path-bearing perf
/// identities, metadata/catalog writes, or early release of in-flight work.
pub(crate) fn render_page_anonymous(
    pdf_path: &Path,
    page_num: u32,
    target_px: u32,
    cancel: Arc<AtomicBool>,
) -> std::io::Result<RenderResult> {
    if cancel.load(Ordering::Acquire) {
        return Err(std::io::ErrorKind::Interrupted.into());
    }
    let read = resolve_read_target(pdf_path).map_err(PdfReadError::into_io)?;
    let request = encode_render_request(
        &read.read_path,
        page_num,
        PdfRenderTarget::LongEdge(target_px),
        None,
        false,
    );
    let response = execute_agent_pdf_request(
        PdfPoolRequest::new(&request, &read.read_path),
        Some(&cancel),
        false,
    )?;
    PdfWorkerPool::parse_render_response(&response.bytes)
}

/// Render an EPUB page after its cache lookup has already resolved the generation.
/// The worker must pass the very same target used for that lookup and its save.
#[allow(clippy::too_many_arguments)]
pub fn render_page_with_read_target(
    logical: &Path,
    read: &ReadTarget,
    page_num: u32,
    target_px: u32,
    password: Option<&str>,
    cancel: Option<Arc<AtomicBool>>,
    priority: JobPriority,
    validity: PdfRenderValidity,
    cancel_policy: CancelWaitPolicy,
) -> std::io::Result<RenderResult> {
    if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "cancelled",
        ));
    }
    render_page_resolved_target(
        logical,
        read,
        page_num,
        PdfRenderTarget::LongEdge(target_px),
        password,
        cancel,
        priority,
        validity,
        cancel_policy,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn render_page_for_display(
    pdf_path: &Path,
    page_num: u32,
    viewport: PdfDisplayTarget,
    swap_page_axes: bool,
    password: Option<&str>,
    cancel: Option<Arc<AtomicBool>>,
    priority: JobPriority,
    validity: PdfRenderValidity,
    cancel_policy: CancelWaitPolicy,
) -> std::io::Result<RenderResult> {
    render_page_target(
        pdf_path,
        page_num,
        PdfRenderTarget::Display {
            viewport,
            swap_page_axes,
        },
        password,
        cancel,
        priority,
        validity,
        cancel_policy,
    )
}

/// 既に解析済みの PDF content type snapshot から AI 用 canonical raster を得る。
///
/// Vector は PDFium render を起動せず [`CanonicalPdfPage::Vector`] を返す。Raster は
/// 本体 AI reconcile と同じ native-long-edge / 8192 cap で render する。render 中に
/// source が差し替わって content type/dims が変わった場合は、実際の解析結果で 1 回だけ
/// target を再計算する。
#[allow(clippy::too_many_arguments)]
pub fn render_page_canonical_raster(
    pdf_path: &Path,
    page_num: u32,
    content_type: PdfPageContentType,
    password: Option<&str>,
    cancel: Option<Arc<AtomicBool>>,
    priority: JobPriority,
    validity: PdfRenderValidity,
    cancel_policy: CancelWaitPolicy,
) -> std::io::Result<CanonicalPdfPage> {
    render_page_canonical_raster_with(content_type, |target_px| {
        render_page(
            pdf_path,
            page_num,
            target_px,
            password,
            cancel.clone(),
            priority,
            validity.clone(),
            cancel_policy,
        )
    })
}

fn render_page_canonical_raster_with(
    content_type: PdfPageContentType,
    mut render: impl FnMut(u32) -> std::io::Result<RenderResult>,
) -> std::io::Result<CanonicalPdfPage> {
    let Some(mut target_px) = canonical_pdf_raster_long_edge(content_type) else {
        return Ok(CanonicalPdfPage::Vector);
    };

    for _attempt in 0..2 {
        let result = render(target_px)?;
        let Some(native_dims) = canonical_pdf_raster_dims(result.content_type) else {
            return Ok(CanonicalPdfPage::Vector);
        };
        let actual_target = canonical_pdf_raster_long_edge(result.content_type)
            .expect("Raster content type always has a native target");
        if actual_target == target_px {
            return Ok(CanonicalPdfPage::Raster {
                image: result.image,
                native_dims,
                page_count: result.page_count,
            });
        }
        target_px = actual_target;
    }

    Err(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        "PDF raster native dimensions changed repeatedly while rendering",
    ))
}

#[allow(clippy::too_many_arguments)]
fn render_page_target(
    pdf_path: &Path,
    page_num: u32,
    target: PdfRenderTarget,
    password: Option<&str>,
    cancel: Option<Arc<AtomicBool>>,
    priority: JobPriority,
    validity: PdfRenderValidity,
    cancel_policy: CancelWaitPolicy,
) -> std::io::Result<RenderResult> {
    if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "cancelled",
        ));
    }

    let read = resolve_read_target(pdf_path).map_err(PdfReadError::into_io)?;

    render_page_resolved_target(
        pdf_path,
        &read,
        page_num,
        target,
        password,
        cancel,
        priority,
        validity,
        cancel_policy,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_page_resolved_target(
    pdf_path: &Path,
    read: &ReadTarget,
    page_num: u32,
    target: PdfRenderTarget,
    password: Option<&str>,
    cancel: Option<Arc<AtomicBool>>,
    priority: JobPriority,
    validity: PdfRenderValidity,
    cancel_policy: CancelWaitPolicy,
) -> std::io::Result<RenderResult> {
    #[cfg(test)]
    if remote_pdf_test_capture(read.read_path.as_path()).is_some() {
        let (bytes, _) = remote_pdf_test_run(|cache| {
            ipc_render(cache, read.read_path.as_path(), page_num, target, password)
        })?;
        return PdfWorkerPool::parse_render_response(&bytes);
    }
    let perf_enabled = crate::perf::is_enabled();
    let perf_key = crate::grid_item::pdf_page_perf_key(pdf_path, page_num);
    let t0 = std::time::Instant::now();
    let (target_px, target_kind, viewport_w, viewport_h) = match target {
        PdfRenderTarget::LongEdge(long) => (long, "long_edge", 0, 0),
        PdfRenderTarget::Display { viewport, .. } => (
            viewport.width_px.max(viewport.height_px),
            "display",
            viewport.width_px,
            viewport.height_px,
        ),
    };

    let pool = get_pool();
    if perf_enabled {
        let busy_count = pool.workers_busy();
        crate::perf::event(
            "pdf",
            "pool_send",
            Some(&perf_key),
            0,
            &[
                ("page", serde_json::Value::from(page_num)),
                ("target_px", serde_json::Value::from(target_px)),
                ("target_kind", serde_json::Value::from(target_kind)),
                ("viewport_w", serde_json::Value::from(viewport_w)),
                ("viewport_h", serde_json::Value::from(viewport_h)),
                ("busy", serde_json::Value::from(busy_count)),
                ("total", serde_json::Value::from(pool.worker_count())),
                ("priority", serde_json::Value::from(format!("{priority:?}"))),
            ],
        );
    }
    let req = encode_render_request(&read.read_path, page_num, target, password, perf_enabled);
    let resp = pool.execute(
        PdfPoolRequest::new(&req, &read.read_path),
        cancel.as_ref(),
        priority,
        Some(perf_key.clone()),
        validity,
        cancel_policy,
    )?;
    let result = PdfWorkerPool::parse_render_response(&resp.bytes);
    if perf_enabled {
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        let metrics_available = resp.worker_render.is_some();
        let worker = resp.worker_render.unwrap_or_default();
        let worker_open_ms = worker.open_us as f64 / 1000.0;
        let worker_page_ms = worker.page_us as f64 / 1000.0;
        let worker_render_ms = worker.render_us as f64 / 1000.0;
        let worker_serialize_ms = worker.serialize_us as f64 / 1000.0;
        let worker_write_ms = worker.write_us as f64 / 1000.0;
        let parent_read_ms = resp.parent_read.read_us as f64 / 1000.0;
        // write/read は同じ pipe 転送を両端から測った重複区間なので加算しない。
        let critical_path_ms = render_critical_path_ms(worker, resp.parent_read);
        let timing_consistent = metrics_available && critical_path_ms <= ms;
        let (render_w, render_h, render_long_px) = result
            .as_ref()
            .map(|result| {
                let w = result.image.width();
                let h = result.image.height();
                (w, h, w.max(h))
            })
            .unwrap_or((0, 0, 0));
        crate::perf::event(
            "pdf",
            "pool_recv",
            Some(&perf_key),
            0,
            &[
                ("page", serde_json::Value::from(page_num)),
                ("rtt_ms", serde_json::Value::from(ms)),
                ("worker_open_ms", serde_json::Value::from(worker_open_ms)),
                ("worker_page_ms", serde_json::Value::from(worker_page_ms)),
                (
                    "worker_render_ms",
                    serde_json::Value::from(worker_render_ms),
                ),
                ("doc_reused", serde_json::Value::from(worker.doc_reused)),
                (
                    "worker_serialize_ms",
                    serde_json::Value::from(worker_serialize_ms),
                ),
                ("worker_write_ms", serde_json::Value::from(worker_write_ms)),
                ("parent_read_ms", serde_json::Value::from(parent_read_ms)),
                (
                    "critical_path_ms",
                    serde_json::Value::from(critical_path_ms),
                ),
                (
                    "unaccounted_ms",
                    serde_json::Value::from((ms - critical_path_ms).max(0.0)),
                ),
                (
                    "timing_consistent",
                    serde_json::Value::from(timing_consistent),
                ),
                (
                    "metrics_available",
                    serde_json::Value::from(metrics_available),
                ),
                (
                    "response_bytes",
                    serde_json::Value::from(worker.response_bytes),
                ),
                (
                    "worker_wire_bytes",
                    serde_json::Value::from(worker.wire_bytes),
                ),
                (
                    "worker_write_calls",
                    serde_json::Value::from(worker.write_calls),
                ),
                (
                    "worker_flush_calls",
                    serde_json::Value::from(worker.flush_calls),
                ),
                (
                    "parent_wire_bytes",
                    serde_json::Value::from(resp.parent_read.wire_bytes),
                ),
                (
                    "parent_read_calls",
                    serde_json::Value::from(resp.parent_read.read_calls),
                ),
                (
                    "parent_pipe_bytes",
                    serde_json::Value::from(resp.parent_read.pipe_bytes),
                ),
                (
                    "parent_pipe_read_calls",
                    serde_json::Value::from(resp.parent_read.pipe_read_calls),
                ),
                ("render_w", serde_json::Value::from(render_w)),
                ("render_h", serde_json::Value::from(render_h)),
                ("render_long_px", serde_json::Value::from(render_long_px)),
                ("ok", serde_json::Value::from(result.is_ok())),
            ],
        );
    }
    result
}

// -----------------------------------------------------------------------
// 公開 API — 非同期版 (UI スレッド用)
// -----------------------------------------------------------------------

/// vector / 明示長辺レンダの長辺ピクセル下限。raster の display/zoom 経路では
/// native 上限を優先するため、極小原稿はこの値を下回り得る。
pub const PDF_RENDER_MIN_LONG_PX: u32 = 256;
/// PDF レンダ結果の長辺ピクセル上限 (テクスチャメモリ保護、`target_px` clamp 上限)。
pub const PDF_RENDER_MAX_LONG_PX: u32 = 8192;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PdfEnumerateKey {
    normalized_path: String,
    password: Option<String>,
    want_direction: bool,
}

impl PdfEnumerateKey {
    fn new(pdf_path: &Path, password: Option<&str>) -> Self {
        Self::with_options(pdf_path, password, EnumerateOptions::default())
    }

    fn with_options(pdf_path: &Path, password: Option<&str>, options: EnumerateOptions) -> Self {
        Self {
            normalized_path: crate::path_key::normalize_keep_drive(pdf_path),
            password: password.map(String::from),
            want_direction: options.want_direction,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct PdfEnumerateRequestId(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct PdfEnumerateWaiterId(u64);

struct PdfEnumerateRunning {
    request_id: PdfEnumerateRequestId,
    source_cancel: Arc<AtomicBool>,
    waiters: HashMap<PdfEnumerateWaiterId, PdfEnumerateReply>,
}

/// Both UI polling and worker blocking waits share the same coordinator/lease.
enum PdfEnumerateReply {
    Ui(mpsc::Sender<Result<PdfEnumerateResult, PdfReadError>>),
    Worker(crossbeam_channel::Sender<Result<PdfEnumerateResult, PdfReadError>>),
}

impl PdfEnumerateReply {
    fn send(&self, result: Result<PdfEnumerateResult, PdfReadError>) -> Result<(), ()> {
        match self {
            Self::Ui(tx) => tx.send(result).map_err(|_| ()),
            Self::Worker(tx) => tx.send(result).map_err(|_| ()),
        }
    }
}

struct PdfEnumerateCoordinatorState {
    next_request_id: u64,
    next_waiter_id: u64,
    running: HashMap<PdfEnumerateKey, PdfEnumerateRunning>,
}

impl Default for PdfEnumerateCoordinatorState {
    fn default() -> Self {
        Self {
            next_request_id: 1,
            next_waiter_id: 1,
            running: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PdfEnumerateStartReason {
    NoRunningRequest,
    PreviousRequestCancelled,
}

struct PdfEnumerateStart {
    request_id: PdfEnumerateRequestId,
    source_cancel: Arc<AtomicBool>,
    reason: PdfEnumerateStartReason,
}

enum PdfEnumerateAdmission {
    JoinedRunning,
    /// Owns the shared worker start, even if this subscriber cancels after registration.
    /// Only the shared source_cancel may suppress it when all waiters have left.
    Start(PdfEnumerateStart),
}

/// UI ナビゲーション用 enumerate の実行中 request と待ち手を一元管理する。
///
/// 同じ `(read_path, password, want_direction)` の request が cancel されず実行中なら、待ち手だけを追加する。
/// 時間窓や完了結果 cache は持たず、完了時には entry 自体を取り除く。
#[derive(Default)]
struct PdfEnumerateCoordinator {
    state: Mutex<PdfEnumerateCoordinatorState>,
    #[cfg(test)]
    registered: Condvar,
}

impl PdfEnumerateCoordinator {
    fn subscribe(
        self: &Arc<Self>,
        key: PdfEnumerateKey,
    ) -> (PdfEnumerateHandle, PdfEnumerateAdmission) {
        let (tx, rx) = mpsc::channel();
        let (lease, admission) = self.subscribe_with_sender(key, tx);
        (
            PdfEnumerateHandle {
                cancel: Arc::new(AtomicBool::new(false)),
                rx,
                lease: Arc::new(Mutex::new(Some(lease))),
            },
            admission,
        )
    }

    fn subscribe_with_sender(
        self: &Arc<Self>,
        key: PdfEnumerateKey,
        tx: mpsc::Sender<Result<PdfEnumerateResult, PdfReadError>>,
    ) -> (PdfEnumerateWaiterLease, PdfEnumerateAdmission) {
        self.subscribe_with_reply(key, PdfEnumerateReply::Ui(tx))
    }

    fn subscribe_with_reply(
        self: &Arc<Self>,
        key: PdfEnumerateKey,
        tx: PdfEnumerateReply,
    ) -> (PdfEnumerateWaiterLease, PdfEnumerateAdmission) {
        let mut retired_waiters = Vec::new();

        let (request_id, waiter_id, admission) = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let waiter_id = PdfEnumerateWaiterId(state.next_waiter_id);
            state.next_waiter_id = state.next_waiter_id.wrapping_add(1).max(1);

            if let Some(running) = state.running.get_mut(&key)
                && !running.source_cancel.load(Ordering::Relaxed)
            {
                let request_id = running.request_id;
                running.waiters.insert(waiter_id, tx);
                (request_id, waiter_id, PdfEnumerateAdmission::JoinedRunning)
            } else {
                let reason = if let Some(cancelled) = state.running.remove(&key) {
                    debug_assert!(cancelled.source_cancel.load(Ordering::Relaxed));
                    retired_waiters.extend(cancelled.waiters.into_values());
                    PdfEnumerateStartReason::PreviousRequestCancelled
                } else {
                    PdfEnumerateStartReason::NoRunningRequest
                };
                let request_id = PdfEnumerateRequestId(state.next_request_id);
                state.next_request_id = state.next_request_id.wrapping_add(1).max(1);
                let source_cancel = Arc::new(AtomicBool::new(false));
                let mut waiters = HashMap::new();
                waiters.insert(waiter_id, tx);
                state.running.insert(
                    key.clone(),
                    PdfEnumerateRunning {
                        request_id,
                        source_cancel: Arc::clone(&source_cancel),
                        waiters,
                    },
                );
                (
                    request_id,
                    waiter_id,
                    PdfEnumerateAdmission::Start(PdfEnumerateStart {
                        request_id,
                        source_cancel,
                        reason,
                    }),
                )
            }
        };

        // cancel 済み entry の待ち手は新 request へ暗黙合流させない。
        for sender in retired_waiters {
            let _ = sender.send(Err(PdfReadError::Other(Arc::new(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "coalesced PDF enumerate source was already cancelled",
            )))));
        }

        let lease = PdfEnumerateWaiterLease {
            coordinator: Arc::clone(self),
            key,
            request_id,
            waiter_id,
            active: AtomicBool::new(true),
        };
        #[cfg(test)]
        self.registered.notify_all();
        (lease, admission)
    }

    fn complete(
        &self,
        key: &PdfEnumerateKey,
        request_id: PdfEnumerateRequestId,
        result: Result<PdfEnumerateResult, PdfReadError>,
    ) {
        let waiters = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if state
                .running
                .get(key)
                .is_some_and(|running| running.request_id == request_id)
            {
                state
                    .running
                    .remove(key)
                    .map(|running| running.waiters.into_values().collect::<Vec<_>>())
                    .unwrap_or_default()
            } else {
                // cancel 後に旧 request が完了しても、同じ key の新 request へ誤配信しない。
                Vec::new()
            }
        };

        for sender in waiters {
            let _ = sender.send(result.clone());
        }
    }

    fn cancel_waiter(
        &self,
        key: &PdfEnumerateKey,
        request_id: PdfEnumerateRequestId,
        waiter_id: PdfEnumerateWaiterId,
    ) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let remove_request = if let Some(running) = state.running.get_mut(key) {
            if running.request_id != request_id {
                return;
            }
            running.waiters.remove(&waiter_id);
            if running.waiters.is_empty() {
                // 最後の waiter 除去と source cancel を同じ lock 内の状態遷移にする。
                running.source_cancel.store(true, Ordering::Relaxed);
                true
            } else {
                false
            }
        } else {
            false
        };
        if remove_request {
            state.running.remove(key);
        }
    }
}

static PDF_ENUMERATE_COORDINATOR: OnceLock<Arc<PdfEnumerateCoordinator>> = OnceLock::new();

fn pdf_enumerate_coordinator() -> &'static Arc<PdfEnumerateCoordinator> {
    PDF_ENUMERATE_COORDINATOR.get_or_init(|| Arc::new(PdfEnumerateCoordinator::default()))
}

struct PdfEnumerateWaiterLease {
    coordinator: Arc<PdfEnumerateCoordinator>,
    key: PdfEnumerateKey,
    request_id: PdfEnumerateRequestId,
    waiter_id: PdfEnumerateWaiterId,
    active: AtomicBool,
}

impl PdfEnumerateWaiterLease {
    fn cancel(&self) {
        if self.active.swap(false, Ordering::AcqRel) {
            self.coordinator
                .cancel_waiter(&self.key, self.request_id, self.waiter_id);
        }
    }
}

impl Drop for PdfEnumerateWaiterLease {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Cancellation owner for a navigation preflight worker. Existing scans read `flag()`;
/// owners must use `cancel()` so a blocking PDF waiter also wakes without polling.
pub(crate) struct NavigationPreflightCancel {
    flag: Arc<AtomicBool>,
    wake: Mutex<Option<crossbeam_channel::Sender<()>>>,
    cancelled: crossbeam_channel::Receiver<()>,
}

impl NavigationPreflightCancel {
    pub(crate) fn new() -> Self {
        let (wake, cancelled) = crossbeam_channel::bounded(0);
        Self {
            flag: Arc::new(AtomicBool::new(false)),
            wake: Mutex::new(Some(wake)),
            cancelled,
        }
    }

    pub(crate) fn flag(&self) -> &Arc<AtomicBool> {
        &self.flag
    }

    pub(crate) fn load(&self, ordering: Ordering) -> bool {
        self.flag.load(ordering)
    }

    pub(crate) fn cancel(&self) {
        self.flag.store(true, Ordering::Release);
        // Disconnect broadcasts to all waiters, including ones registered after cancel.
        self.wake.lock().unwrap_or_else(|p| p.into_inner()).take();
    }
}

/// Worker-only synchronous navigation enumeration: same Critical worker and coalescing
/// as UI navigation, with a waiter lease scoped to this call (also between candidates).
/// Resolving EPUBs stays on the caller's worker and retains the same generation lease.
pub(crate) fn enumerate_pages_for_navigation(
    pdf_path: &Path,
    password: Option<&str>,
    cancel: &NavigationPreflightCancel,
    options: EnumerateOptions,
) -> std::io::Result<PdfEnumerateResult> {
    if cancel.load(Ordering::Acquire) {
        return Err(pre_registration_interrupted().into_io());
    }
    let read = resolve_read_target(pdf_path).map_err(PdfReadError::into_io)?;
    if cancel.load(Ordering::Acquire) {
        return Err(pre_registration_interrupted().into_io());
    }
    let (tx, rx) = crossbeam_channel::unbounded();
    let lease = subscribe_known_enumeration_with_reply(
        pdf_enumerate_coordinator(),
        pdf_path,
        read,
        password,
        options,
        PdfEnumerateReply::Worker(tx),
        start_enumerate_worker,
    );
    let result = crossbeam_channel::select_biased! {
        recv(cancel.cancelled) -> _ => Err(pre_registration_interrupted()),
        recv(rx) -> result => result.unwrap_or_else(|_| Err(PdfReadError::Other(Arc::new(std::io::Error::other("PDF enumeration worker disconnected"))))),
    };
    drop(lease);
    if cancel.load(Ordering::Acquire) {
        return Err(pre_registration_interrupted().into_io());
    }
    result.map_err(PdfReadError::into_io)
}

/// UI ナビゲーション経路の PDF ページ列挙ハンドル。
///
/// 各 caller が個別のハンドルと receiver を所有する。同じ実行中 request に合流していても、
/// このハンドルだけを `cancel()` / drop でき、最後の待ち手が離れた時だけ source request を
/// cancel する。
pub struct PdfEnumerateHandle {
    /// この待ち手だけの cancel 状態。App の stale-result guard でも参照する。
    pub cancel: Arc<AtomicBool>,
    pub rx: mpsc::Receiver<Result<PdfEnumerateResult, PdfReadError>>,
    lease: Arc<Mutex<Option<PdfEnumerateWaiterLease>>>,
}

impl PdfEnumerateHandle {
    /// この待ち手だけを明示キャンセルする。全待ち手が離れた場合だけ source へ伝搬する。
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(lease) = self.lease.lock().unwrap_or_else(|p| p.into_inner()).take() {
            lease.cancel();
        }
    }
}

impl Drop for PdfEnumerateHandle {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(lease) = self.lease.lock().unwrap_or_else(|p| p.into_inner()).take() {
            lease.cancel();
        }
    }
}

pub(crate) fn completed_enumerate_handle(
    pdf_path: &Path,
    result: std::io::Result<Vec<PdfPageEntry>>,
) -> PdfEnumerateHandle {
    completed_enumerate_result_handle(pdf_path, result.map(Into::into))
}

pub(crate) fn completed_enumerate_result_handle(
    pdf_path: &Path,
    result: std::io::Result<PdfEnumerateResult>,
) -> PdfEnumerateHandle {
    let coordinator = Arc::new(PdfEnumerateCoordinator::default());
    let key = PdfEnumerateKey::new(pdf_path, None);
    let (handle, admission) = coordinator.subscribe(key.clone());
    let PdfEnumerateAdmission::Start(start) = admission else {
        unreachable!("a fresh test coordinator must start one request");
    };
    coordinator.complete(&key, start.request_id, result.map_err(Into::into));
    handle
}

#[cfg(test)]
pub(crate) fn completed_enumerate_handle_for_test(
    pdf_path: &Path,
    result: std::io::Result<Vec<PdfPageEntry>>,
) -> PdfEnumerateHandle {
    completed_enumerate_handle(pdf_path, result)
}

/// Keep the real coordinator/request correlation while delivering completion after
/// the consumer's close. No PDFium process or timing-dependent worker is needed.
#[cfg(test)]
pub(crate) fn pending_enumerate_handle_for_test(
    pdf_path: &Path,
) -> (
    PdfEnumerateHandle,
    impl FnOnce(std::io::Result<Vec<PdfPageEntry>>),
) {
    let coordinator = Arc::new(PdfEnumerateCoordinator::default());
    let key = PdfEnumerateKey::new(pdf_path, None);
    let (handle, admission) = coordinator.subscribe(key.clone());
    let PdfEnumerateAdmission::Start(start) = admission else {
        unreachable!("a fresh test coordinator must start one request");
    };
    (handle, move |result| {
        coordinator.complete(
            &key,
            start.request_id,
            result.map(Into::into).map_err(Into::into),
        );
    })
}

/// UI および worker preflight のナビゲーション経路の PDF ページ列挙。
///
/// Ctrl+↑↓ で PDF を高速連打したときの grid 更新頻度を上げるため、以下を組み合わせる:
///
/// 1. **pool 初期化を列挙スレッド内で行う** — 初回の子プロセス起動完了を UI スレッドで
///    待たず、呼び出し元へ直ちにハンドルを返す。
/// 2. **multi-process pool + `JobPriority::Critical`** — Normal priority のキャッシュ作成等を
///    押しのけて先に処理する。
/// 3. **実行中 request を `(read_path, password, want_direction)` で共有する** — 同じ PDF の再オープンは既存の
///    PDFium 処理へ待ち手として合流する。時間窓や完了結果 cache は使わない。
/// 4. **待ち手単位の cancel** — 各 `PdfEnumerateHandle` は個別に離脱でき、最後の待ち手が
///    離れた時だけ pool request の cancel token を立てる。
struct PdfEnumerateAdmissionTask {
    logical: PathBuf,
    password: Option<String>,
    options: EnumerateOptions,
    cancel: Arc<AtomicBool>,
    lease: Arc<Mutex<Option<PdfEnumerateWaiterLease>>>,
    reply: mpsc::Sender<Result<PdfEnumerateResult, PdfReadError>>,
}

struct PdfEnumerateStartWork {
    logical: PathBuf,
    read: ReadTarget,
    password: Option<String>,
    worker_options: EnumerateOptions,
    key: PdfEnumerateKey,
    coordinator: Arc<PdfEnumerateCoordinator>,
    start: PdfEnumerateStart,
}

static EPUB_ENUMERATE_ADMISSION_TX: OnceLock<
    Result<mpsc::Sender<PdfEnumerateAdmissionTask>, String>,
> = OnceLock::new();

fn epub_enumerate_admission_sender()
-> Result<&'static mpsc::Sender<PdfEnumerateAdmissionTask>, PdfReadError> {
    EPUB_ENUMERATE_ADMISSION_TX
        .get_or_init(|| {
            let (tx, rx) = mpsc::channel();
            std::thread::Builder::new()
                .name("epub-enumerate-admission".into())
                .spawn(move || {
                    while let Ok(task) = rx.recv() {
                        run_pdf_enumerate_admission(task);
                    }
                })
                .map(|_| tx)
                .map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(|reason| {
            PdfReadError::Other(Arc::new(std::io::Error::other(format!(
                "failed to start PDF enumerate admission thread: {reason}"
            ))))
        })
}

pub fn enumerate_pages_async(pdf_path: &Path, password: Option<&str>) -> PdfEnumerateHandle {
    enumerate_pages_async_with_options(pdf_path, password, EnumerateOptions::default())
}

pub fn enumerate_pages_async_with_options(
    pdf_path: &Path,
    password: Option<&str>,
    options: EnumerateOptions,
) -> PdfEnumerateHandle {
    enumerate_pages_async_with_options_start(pdf_path, password, options, start_enumerate_worker)
}

fn enumerate_pages_async_with_options_start(
    pdf_path: &Path,
    password: Option<&str>,
    options: EnumerateOptions,
    start_worker: impl FnOnce(PdfEnumerateStartWork),
) -> PdfEnumerateHandle {
    match read_target_without_io(pdf_path) {
        Some(Ok(read)) => {
            return subscribe_known_enumeration(
                pdf_enumerate_coordinator(),
                pdf_path,
                read,
                password,
                options,
                start_worker,
            );
        }
        Some(Err(error)) => return failed_enumerate_handle(error),
        None => {}
    }

    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let lease = Arc::new(Mutex::new(None));
    let handle = PdfEnumerateHandle {
        cancel: Arc::clone(&cancel),
        rx,
        lease: Arc::clone(&lease),
    };
    let task = PdfEnumerateAdmissionTask {
        logical: pdf_path.to_owned(),
        password: password.map(str::to_owned),
        options,
        cancel,
        lease,
        reply: tx.clone(),
    };
    match epub_enumerate_admission_sender() {
        Ok(sender) => {
            if sender.send(task).is_err() {
                let _ = tx.send(Err(PdfReadError::Other(Arc::new(std::io::Error::other(
                    "PDF enumerate admission thread disconnected",
                )))));
            }
        }
        Err(error) => {
            let _ = tx.send(Err(error));
        }
    }
    handle
}

fn failed_enumerate_handle(error: PdfReadError) -> PdfEnumerateHandle {
    let (tx, rx) = mpsc::channel();
    let _ = tx.send(Err(error));
    PdfEnumerateHandle {
        cancel: Arc::new(AtomicBool::new(false)),
        rx,
        lease: Arc::new(Mutex::new(None)),
    }
}

fn subscribe_known_enumeration(
    coordinator: &Arc<PdfEnumerateCoordinator>,
    logical: &Path,
    read: ReadTarget,
    password: Option<&str>,
    options: EnumerateOptions,
    start_worker: impl FnOnce(PdfEnumerateStartWork),
) -> PdfEnumerateHandle {
    let (tx, rx) = mpsc::channel();
    let lease = subscribe_known_enumeration_with_reply(
        coordinator,
        logical,
        read,
        password,
        options,
        PdfEnumerateReply::Ui(tx),
        start_worker,
    );
    PdfEnumerateHandle {
        cancel: Arc::new(AtomicBool::new(false)),
        rx,
        lease: Arc::new(Mutex::new(Some(lease))),
    }
}

fn subscribe_known_enumeration_with_reply(
    coordinator: &Arc<PdfEnumerateCoordinator>,
    logical: &Path,
    read: ReadTarget,
    password: Option<&str>,
    options: EnumerateOptions,
    reply: PdfEnumerateReply,
    start_worker: impl FnOnce(PdfEnumerateStartWork),
) -> PdfEnumerateWaiterLease {
    let worker_options = enumerate_worker_options(&read, options);
    let key = PdfEnumerateKey::with_options(read.read_path.as_path(), password, worker_options);
    let (lease, admission) = coordinator.subscribe_with_reply(key.clone(), reply);
    match admission {
        PdfEnumerateAdmission::Start(start) => start_worker(PdfEnumerateStartWork {
            logical: logical.to_owned(),
            read,
            password: password.map(str::to_owned),
            worker_options,
            key,
            coordinator: Arc::clone(coordinator),
            start,
        }),
        PdfEnumerateAdmission::JoinedRunning if crate::perf::is_enabled() => {
            let perf_key = crate::grid_item::pdf_file_perf_key(logical);
            crate::perf::event("pdf", "enumerate_join", Some(&perf_key), 0, &[]);
        }
        PdfEnumerateAdmission::JoinedRunning => {}
    }
    lease
}

fn run_pdf_enumerate_admission(task: PdfEnumerateAdmissionTask) {
    run_pdf_enumerate_admission_before_start(task, || {});
}

fn run_pdf_enumerate_admission_before_start(
    task: PdfEnumerateAdmissionTask,
    before_start: impl FnOnce(),
) {
    if complete_pre_registration_cancel(&task.cancel, &task.reply) {
        return;
    }
    let read = match resolve_read_target(&task.logical) {
        Ok(read) => read,
        Err(error) => {
            let _ = task.reply.send(Err(error));
            return;
        }
    };
    if complete_pre_registration_cancel(&task.cancel, &task.reply) {
        return;
    }
    let worker_options = enumerate_worker_options(&read, task.options);
    let key = PdfEnumerateKey::with_options(
        read.read_path.as_path(),
        task.password.as_deref(),
        worker_options,
    );
    let coordinator = Arc::clone(pdf_enumerate_coordinator());
    let (registered, admission) =
        coordinator.subscribe_with_sender(key.clone(), task.reply.clone());
    {
        let mut lease = task
            .lease
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *lease = Some(registered);
        if task.cancel.load(Ordering::Relaxed)
            && let Some(registered) = lease.take()
        {
            registered.cancel();
        }
    }
    before_start();
    if task.cancel.load(Ordering::Relaxed) {
        let _ = task.reply.send(Err(pre_registration_interrupted()));
    }
    // Registration transferred the shared start responsibility to this admission.
    // Cancelling this UI waiter must not strand an already joined UI/preflight waiter.
    // start_enumerate_worker checks source_cancel, which represents all waiters leaving.
    let PdfEnumerateAdmission::Start(start) = admission else {
        if crate::perf::is_enabled() {
            let perf_key = crate::grid_item::pdf_file_perf_key(&task.logical);
            crate::perf::event("pdf", "enumerate_join", Some(&perf_key), 0, &[]);
        }
        return;
    };
    start_enumerate_worker(PdfEnumerateStartWork {
        logical: task.logical,
        read,
        password: task.password,
        worker_options,
        key,
        coordinator,
        start,
    });
}

fn start_enumerate_worker(work: PdfEnumerateStartWork) {
    let PdfEnumerateStartWork {
        logical,
        read,
        password,
        worker_options,
        key,
        coordinator,
        start,
    } = work;
    if start.source_cancel.load(Ordering::Relaxed) {
        return;
    }
    let perf_key = crate::grid_item::pdf_file_perf_key(&logical);
    if crate::perf::is_enabled() {
        let reason = match start.reason {
            PdfEnumerateStartReason::NoRunningRequest => "no_running_request",
            PdfEnumerateStartReason::PreviousRequestCancelled => "previous_request_cancelled",
        };
        crate::perf::event(
            "pdf",
            "enumerate_send",
            Some(&perf_key),
            0,
            &[("reason", serde_json::Value::from(reason))],
        );
    }
    let request = encode_enumerate_request(&read.read_path, password.as_deref(), worker_options);
    let request_id = start.request_id;
    let source_cancel = start.source_cancel;
    let coordinator_worker = Arc::clone(&coordinator);
    let key_worker = key.clone();
    if let Err(error) = std::thread::Builder::new()
        .name("pdf-enumerate-nav".into())
        .spawn(move || {
            let result = execute_enumerate_request(
                PdfPoolRequest::new(&request, &read.read_path),
                Some(&source_cancel),
                JobPriority::Critical,
                Some(perf_key),
                PdfRenderValidity::Unscoped,
                CancelWaitPolicy::AbortOnCancel,
            )
            .and_then(|response| PdfWorkerPool::parse_enumerate_response(&response.bytes))
            .map_err(PdfReadError::from_io)
            .map(|mut result| {
                display_enumerated_pages(&mut result, &read);
                result
            });
            coordinator_worker.complete(&key_worker, request_id, result);
        })
    {
        coordinator.complete(
            &key,
            request_id,
            Err(PdfReadError::Other(Arc::new(std::io::Error::other(
                format!("failed to start PDF page enumeration thread: {error}"),
            )))),
        );
    }
}

fn pre_registration_interrupted() -> PdfReadError {
    PdfReadError::Other(Arc::new(std::io::Error::new(
        std::io::ErrorKind::Interrupted,
        "PDF enumeration cancelled before registration",
    )))
}

fn complete_pre_registration_cancel(
    cancel: &AtomicBool,
    sender: &mpsc::Sender<Result<PdfEnumerateResult, PdfReadError>>,
) -> bool {
    if cancel.load(Ordering::Relaxed) {
        let _ = sender.send(Err(pre_registration_interrupted()));
        true
    } else {
        false
    }
}

fn resolve_render_target_long_edge(
    target: PdfRenderTarget,
    page_w: f32,
    page_h: f32,
    content_type: PdfPageContentType,
) -> u32 {
    let PdfRenderTarget::Display {
        viewport,
        swap_page_axes,
    } = target
    else {
        let PdfRenderTarget::LongEdge(long) = target else {
            unreachable!()
        };
        return long.max(1);
    };
    resolve_display_target_long_edge(viewport, page_w, page_h, swap_page_axes, content_type, None)
}

fn resolve_display_target_long_edge(
    viewport: PdfDisplayTarget,
    page_w: f32,
    page_h: f32,
    swap_page_axes: bool,
    content_type: PdfPageContentType,
    content_bbox_size: Option<(f32, f32)>,
) -> u32 {
    let page_w = page_w.max(1.0);
    let page_h = page_h.max(1.0);
    let (bbox_w, bbox_h) = content_bbox_size.unwrap_or((1.0, 1.0));
    let visible_w = page_w * bbox_w.clamp(0.001, 1.0);
    let visible_h = page_h * bbox_h.clamp(0.001, 1.0);
    let (page_w, page_h, visible_w, visible_h) = if swap_page_axes {
        (page_h, page_w, visible_h, visible_w)
    } else {
        (page_w, page_h, visible_w, visible_h)
    };
    let viewport_w = viewport.width_px.max(1) as f32;
    let viewport_h = viewport.height_px.max(1) as f32;
    let long = page_w.max(page_h);

    let required = match viewport.fit_mode {
        PdfDisplayFitMode::Page => long * (viewport_w / visible_w).min(viewport_h / visible_h),
        PdfDisplayFitMode::Width => long * viewport_w / visible_w,
        PdfDisplayFitMode::Height => long * viewport_h / visible_h,
        PdfDisplayFitMode::Original => viewport_w.max(viewport_h),
    };
    let mut target_px = (required * PDF_DISPLAY_RENDER_HEADROOM).ceil() as u32;
    target_px = target_px.clamp(PDF_RENDER_MIN_LONG_PX, PDF_RENDER_MAX_LONG_PX);
    if matches!(viewport.fit_mode, PdfDisplayFitMode::Original) {
        target_px = target_px.max(PDF_ORIGINAL_RENDER_MIN_LONG_PX);
    }
    if let Some(native_long) = content_type.native_long_edge() {
        // スキャン原稿より大きく rasterize しても情報は増えない。極小原稿では
        // 256px 下限より native 上限を優先する。
        target_px = target_px.min(native_long.max(1));
    }
    target_px
}

/// PDF ページのポイント寸法を target ピクセルにフィットさせる。
fn fit_to_target(w: f32, h: f32, target: f32) -> (f32, f32) {
    let long = w.max(h);
    if long <= 0.0 {
        return (w, h);
    }
    let target = target.round().clamp(1.0, u32::MAX as f32) as u32;
    let Some(source_dims) = (PdfPageSizePoints {
        width: w,
        height: h,
    })
    .catalog_layout_dims() else {
        let scale = target as f32 / long;
        return (w * scale, h * scale);
    };
    let (width, height) = render_dimensions_for_layout(target, source_dims);
    (width as f32, height as f32)
}

/// The same integer sizing contract is used by the worker and cache sufficiency checks.
pub(crate) fn render_dimensions_for_layout(target: u32, layout_dims: (u32, u32)) -> (u32, u32) {
    crate::fast_resize::aspect_accurate_fit_dimensions(
        (target, target),
        (target, target),
        layout_dims,
    )
}

pub(crate) fn raster_matches_render_target(
    cached_long: u32,
    target: u32,
    layout_dims: Option<(u32, u32)>,
) -> bool {
    let ratio = cached_long as f32 / target.max(1) as f32;
    if (0.9..=1.1).contains(&ratio) {
        return true;
    }
    // Only undersized rasters need the integer sizing calculation. Thin pages can
    // legitimately render below 90% of target to preserve the existing aspect accuracy.
    if ratio >= 0.9 {
        return false;
    }
    let Some(layout_dims) = layout_dims else {
        return false;
    };
    let (w, h) = render_dimensions_for_layout(target, layout_dims);
    (0.9..=1.1).contains(&(cached_long as f32 / w.max(h) as f32))
}

// -----------------------------------------------------------------------
// tests
// -----------------------------------------------------------------------
//
// PDFium を実際に使うテストは CI で flakey (DLL 展開が走る等) なので、
// ここでは純粋ロジック — IPC のシリアライズ/デシリアライズと PdfDocumentInfo の整形 — だけ検証。

/// Probe-only helper for §1.858 B delete probes in other modules.
#[cfg(test)]
pub(crate) fn probe_minimal_pdf_for_858b() -> Vec<u8> {
    tests::minimal_direction_pdf_for_probe()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::epub_cache::{GenerationRow, SourceGuard, SourceState};
    use std::fs;

    #[test]
    fn upscale_slot_worker_raster_metadata_skips_page_point_getter() {
        let analyzed = std::cell::Cell::new(0);
        let dims = page_upscale_selection_dims_with_metadata(
            0,
            &AtomicBool::new(false),
            || {
                analyzed.set(analyzed.get() + 1);
                Ok(PdfPageAnalysis {
                    content_type: PdfPageContentType::Raster { w: 12000, h: 18000 },
                    page_count: 1,
                })
            },
            || panic!("native raster dimensions do not need a point-size query"),
        )
        .unwrap();
        assert_eq!(analyzed.get(), 1);
        assert_eq!(dims, [12000, 18000]);
    }

    #[test]
    fn upscale_slot_worker_vector_metadata_reads_requested_exact_page_points() {
        let analyzed = std::cell::Cell::new(0);
        let point_queries = std::cell::Cell::new(0);
        let dims = page_upscale_selection_dims_with_metadata(
            1,
            &AtomicBool::new(false),
            || {
                analyzed.set(analyzed.get() + 1);
                Ok(PdfPageAnalysis {
                    content_type: PdfPageContentType::Vector,
                    page_count: 2,
                })
            },
            || {
                point_queries.set(point_queries.get() + 1);
                // 72.1199 rounds to 300 px at 300 dpi. Rounding to catalog's
                // 1/1000 point first would incorrectly turn this into 301 px.
                Ok(vec![(612.0, 792.0), (72.1199, 144.0)])
            },
        )
        .unwrap();
        assert_eq!(analyzed.get(), 1);
        assert_eq!(point_queries.get(), 1);
        assert_eq!(dims, [300, 600]);
    }

    #[test]
    fn upscale_slot_worker_unavailable_or_invalid_metadata_never_uses_render_size() {
        let cancel = AtomicBool::new(false);
        assert!(
            page_upscale_selection_dims_with_metadata(
                0,
                &cancel,
                || Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "metadata unavailable"
                )),
                || panic!("unknown page kind must not request point sizes"),
            )
            .is_err()
        );
        assert!(
            page_upscale_selection_dims_with_metadata(
                1,
                &cancel,
                || Ok(PdfPageAnalysis {
                    content_type: PdfPageContentType::Vector,
                    page_count: 2
                }),
                || Ok(vec![(612.0, 792.0)]),
            )
            .is_err()
        );
        assert!(
            page_upscale_selection_dims_with_metadata(
                0,
                &cancel,
                || Ok(PdfPageAnalysis {
                    content_type: PdfPageContentType::Raster { w: 0, h: 9000 },
                    page_count: 1
                }),
                || Ok(vec![(612.0, 792.0)]),
            )
            .is_err()
        );
        for invalid in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(
                page_upscale_selection_dims_with_metadata(
                    0,
                    &cancel,
                    || Ok(PdfPageAnalysis {
                        content_type: PdfPageContentType::Vector,
                        page_count: 1
                    }),
                    || Ok(vec![(invalid, 792.0)]),
                )
                .is_err()
            );
        }
        assert!(
            page_upscale_selection_dims_with_metadata(
                0,
                &cancel,
                || Ok(PdfPageAnalysis {
                    content_type: PdfPageContentType::Vector,
                    page_count: 1
                }),
                || Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "invalid point metadata"
                )),
            )
            .is_err()
        );
    }

    #[test]
    fn upscale_slot_worker_cancellation_stops_before_the_next_metadata_getter() {
        let cancel = AtomicBool::new(true);
        assert!(
            page_upscale_selection_dims_with_metadata(
                0,
                &cancel,
                || panic!("cancelled request must not analyze a page"),
                || panic!("cancelled request must not query points"),
            )
            .is_err()
        );
        cancel.store(false, Ordering::Release);
        assert!(
            page_upscale_selection_dims_with_metadata(
                0,
                &cancel,
                || {
                    cancel.store(true, Ordering::Release);
                    Ok(PdfPageAnalysis {
                        content_type: PdfPageContentType::Vector,
                        page_count: 1,
                    })
                },
                || panic!("cancellation after analysis must skip the point-size getter"),
            )
            .is_err()
        );
    }

    fn resolved_test_path(path: &Path) -> ResolvedReadPath {
        resolve_read_target(path).unwrap().read_path.clone()
    }

    struct TestSource(SourceState);
    impl SourceGuard for TestSource {
        fn state(&self) -> std::io::Result<SourceState> {
            Ok(self.0)
        }
    }

    fn publish_test_generation(db: &mut EpubCache, root: &Path, source: &Path) -> GenerationRow {
        let state = epub_cache::source_state(&fs::metadata(source).unwrap());
        let id = db.reserve_output(source).unwrap().generation_id();
        let pdf = epub_cache::generation_file(root, source, id);
        fs::create_dir_all(pdf.parent().unwrap()).unwrap();
        fs::write(&pdf, b"%PDF-1.4\n").unwrap();
        let row = GenerationRow {
            generation_id: id,
            src_path_key: epub_cache::src_key(source),
            src_path: source.to_owned(),
            src_state: state,
            src_sha256: "full".into(),
            src_head_hash: "head".into(),
            pdf_file: pdf,
            pdf_size: 9,
            page_count: 1,
            direction: "rtl".into(),
            profile: "reflow-v1".into(),
            created_at: 1,
            output_version: epub_cache::CONVERTER_OUTPUT_VERSION,
        };
        assert!(matches!(
            db.publish(&row, &TestSource(state)),
            Ok(epub_cache::PublishOutcome::Published)
        ));
        row
    }

    #[test]
    fn pdf_resolver_classification_and_passthrough_are_pure() {
        let epub_io_calls = std::cell::Cell::new(0);
        let pdf = Path::new("book.pdf");
        assert_eq!(classify_read_path(pdf), ReadPathClass::Passthrough);
        assert_eq!(
            classify_read_path(Path::new("book.txt")),
            ReadPathClass::Passthrough
        );
        assert_eq!(
            classify_read_path(Path::new("book.EPUB")),
            ReadPathClass::Epub
        );
        let target = passthrough_read_target(pdf);
        assert_eq!(target.read_path.as_path(), pdf);
        assert_eq!(
            target.stamp,
            DocumentStamp::File {
                mtime: None,
                size: None
            }
        );
        let resolved = resolve_read_target_with(pdf, |_| {
            epub_io_calls.set(epub_io_calls.get() + 1);
            Err(PdfReadError::NotConverted)
        })
        .unwrap();
        assert_eq!(resolved, target);
        assert_eq!(epub_io_calls.get(), 0);
        assert!(matches!(
            resolve_read_target_with(Path::new("book.epub"), |_| {
                epub_io_calls.set(epub_io_calls.get() + 1);
                Err(PdfReadError::NotConverted)
            }),
            Err(PdfReadError::NotConverted)
        ));
        assert_eq!(epub_io_calls.get(), 1);
    }

    #[test]
    fn converted_pdf_verifier_only_accepts_reserved_output_type() {
        let _verify: fn(
            &epub_cache::ReservedOutput,
            usize,
        ) -> Result<(), crate::epub_convert::EpubConvertError> = verify_converted_pdf;
        let _physical: fn(&epub_cache::ReservedOutput) -> ResolvedReadPath =
            ResolvedReadPath::physical_converter_output;
    }

    #[test]
    fn epub_display_attributes_are_separate_from_generation_stamp() {
        let logical = Path::new("generation.epub");
        let target = ReadTargetData {
            read_path: resolved_test_path(Path::new("generation.pdf")),
            stamp: DocumentStamp::Generation {
                id: 31,
                pdf_size: 900,
            },
            display_source_state: Some(SourceState {
                mtime_ticks: 116_444_736_000_000_000 + 42 * 10_000_000,
                size: 123,
            }),
            epub_direction: Some(PdfReadingDirection::R2L),
        }
        .with_read_lease(acquire_epub_read_lease(logical));
        let mut result = PdfEnumerateResult::from(vec![PdfPageEntry {
            page_num: 0,
            mtime: 999,
            file_size: 900,
        }]);
        display_enumerated_pages(&mut result, &target);
        assert_eq!(result.pages[0].mtime, 42);
        assert_eq!(result.pages[0].file_size, 123);
        assert_eq!(result.direction, Some(PdfReadingDirection::R2L));
        assert_eq!(result.stamp, Some(target.stamp.clone()));
        assert!(
            !enumerate_worker_options(
                &target,
                EnumerateOptions {
                    want_direction: true
                }
            )
            .want_direction
        );
        assert_eq!(
            target.stamp,
            DocumentStamp::Generation {
                id: 31,
                pdf_size: 900
            }
        );
    }

    #[test]
    fn epub_resolver_pins_first_generation_across_retire_and_republish() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("book.epub");
        fs::write(&source, b"first").unwrap();
        let mut db = EpubCache::open_at(root.path()).unwrap();
        let first = publish_test_generation(&mut db, root.path(), &source);
        let pinned = Mutex::new(HashMap::new());
        let target = resolve_epub_at(&source, root.path(), &pinned).unwrap();
        assert_eq!(target.epub_direction, Some(PdfReadingDirection::R2L));
        assert_eq!(
            target.stamp,
            DocumentStamp::Generation {
                id: first.generation_id,
                pdf_size: 9
            }
        );
        db.retire_current(&first.src_path_key).unwrap();
        assert_eq!(
            resolve_epub_at(&source, root.path(), &pinned).unwrap(),
            target
        );
        fs::write(&source, b"second, changed size").unwrap();
        let mut another_connection = EpubCache::open_at(root.path()).unwrap();
        let second = publish_test_generation(&mut another_connection, root.path(), &source);
        assert_ne!(first.generation_id, second.generation_id);
        assert_eq!(
            resolve_epub_at(&source, root.path(), &pinned).unwrap(),
            target
        );
        let fresh = Mutex::new(HashMap::new());
        assert_eq!(
            resolve_epub_at(&source, root.path(), &fresh).unwrap().stamp,
            DocumentStamp::Generation {
                id: second.generation_id,
                pdf_size: 9
            }
        );
    }

    #[test]
    fn epub_folder_ledger_coverage_blocks_only_books_below_that_folder() {
        let root = tempfile::tempdir().unwrap();
        let covered = root.path().join("shelf").join("book.epub");
        let other = root.path().join("other").join("book.epub");
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let covered_thread = covered.clone();
        let holder = std::thread::spawn(move || {
            with_epub_pin_guard(&covered_thread, || {
                ready_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            });
        });
        ready_rx.recv().unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let folder = covered.parent().unwrap().to_path_buf();
        let migrator = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            with_epub_pin_coverage(&[folder], || entered_tx.send(()).unwrap());
        });
        started_rx.recv().unwrap();
        // The pending folder migration must not stop an unrelated book.
        with_epub_pin_guard(&other, || {});
        assert!(
            entered_rx
                .recv_timeout(std::time::Duration::from_millis(300))
                .is_err()
        );
        release_tx.send(()).unwrap();
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        holder.join().unwrap();
        migrator.join().unwrap();
    }

    #[test]
    fn epub_ledger_key_ranges_normalize_case_and_separators() {
        let mut range = Vec::new();
        EpubPinCoverage::PathAndDescendants(PathBuf::from(r"C:\Books\Cover.PNG"))
            .append_matches(&mut range);
        assert!(
            range
                .iter()
                .any(|member| member.contains("c:/books/cover.png"))
        );
        assert!(
            range
                .iter()
                .any(|member| member.contains("c:/books/cover.png/book.epub"))
        );
        assert!(
            range
                .iter()
                .any(|member| member.contains("c:/books/cover.png::page_0"))
        );
        assert!(
            !range
                .iter()
                .any(|member| member.contains("c:/books/cover.pngx/book.epub"))
        );
    }

    #[test]
    fn nonoverlapping_epub_ledger_ranges_run_concurrently() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("first");
        let second = root.path().join("second");
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let holder = std::thread::spawn(move || {
            with_epub_pin_coverage(&[first], || {
                ready_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            });
        });
        ready_rx.recv().unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let second_range = std::thread::spawn(move || {
            with_epub_pin_coverage(&[second], || entered_tx.send(()).unwrap());
        });
        let entered_before_release = entered_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .is_ok();
        release_tx.send(()).unwrap();
        holder.join().unwrap();
        second_range.join().unwrap();
        assert!(entered_before_release, "unrelated ranges must not wait");
    }

    #[test]
    fn overlapping_epub_ledger_ranges_wait_for_each_other() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("cover.png");
        let nested = first.join("book.epub");
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let holder = std::thread::spawn(move || {
            with_epub_pin_coverage(&[first], || {
                ready_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            });
        });
        ready_rx.recv().unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let second_range = std::thread::spawn(move || {
            with_epub_pin_coverage(&[nested], || entered_tx.send(()).unwrap());
        });
        let entered_before_release = entered_rx
            .recv_timeout(std::time::Duration::from_millis(200))
            .is_ok();
        release_tx.send(()).unwrap();
        if !entered_before_release {
            entered_rx
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap();
        }
        holder.join().unwrap();
        second_range.join().unwrap();
        assert!(!entered_before_release, "overlapping ranges must wait");
    }

    #[test]
    fn epub_resolver_rejects_changed_source_and_detaches_missing_pdf() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("book.epub");
        fs::write(&source, b"first").unwrap();
        let mut db = EpubCache::open_at(root.path()).unwrap();
        let row = publish_test_generation(&mut db, root.path(), &source);
        fs::write(&source, b"changed size").unwrap();
        assert!(matches!(
            resolve_epub_at(&source, root.path(), &Mutex::new(HashMap::new())),
            Err(PdfReadError::NotConverted)
        ));
        fs::write(&source, b"first").unwrap();
        // Restore the exact recorded state for the missing-file branch.
        let state = epub_cache::source_state(&fs::metadata(&source).unwrap());
        if state != row.src_state {
            let newer = publish_test_generation(&mut db, root.path(), &source);
            fs::remove_file(&newer.pdf_file).unwrap();
            assert!(matches!(
                resolve_epub_at(&source, root.path(), &Mutex::new(HashMap::new())),
                Err(PdfReadError::NotConverted)
            ));
            assert!(db.current_generation(&row.src_path_key).unwrap().is_none());
        } else {
            fs::remove_file(&row.pdf_file).unwrap();
            assert!(matches!(
                resolve_epub_at(&source, root.path(), &Mutex::new(HashMap::new())),
                Err(PdfReadError::NotConverted)
            ));
            assert!(db.current_generation(&row.src_path_key).unwrap().is_none());
        }
    }

    #[test]
    fn epub_gate_disabled_is_typed() {
        let gate = GateOutcome::Disabled(epub_cache::GateReason::Schema(
            epub_cache::CacheError::InvalidState("test gate"),
        ));
        assert!(matches!(
            ensure_epub_gate(&gate),
            Err(PdfReadError::EpubUnavailable { .. })
        ));
    }

    #[test]
    fn epub_resolver_concurrent_first_writer_wins() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("book.epub");
        fs::write(&source, b"first").unwrap();
        let mut db = EpubCache::open_at(root.path()).unwrap();
        let row = publish_test_generation(&mut db, root.path(), &source);
        let pinned = Arc::new(Mutex::new(HashMap::new()));
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let source = source.clone();
                let root = root.path().to_owned();
                let pinned = Arc::clone(&pinned);
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    resolve_epub_at(&source, &root, &pinned).unwrap()
                })
            })
            .collect();
        for handle in handles {
            assert_eq!(
                handle.join().unwrap().stamp,
                DocumentStamp::Generation {
                    id: row.generation_id,
                    pdf_size: 9
                }
            );
        }
        assert_eq!(pinned.lock().unwrap().len(), 1);
    }

    #[test]
    fn enumerate_uses_read_path_for_coalescing() {
        let root = tempfile::tempdir().unwrap();
        let first_source = root.path().join("first.epub");
        let second_source = root.path().join("second.epub");
        fs::write(&first_source, b"first").unwrap();
        fs::write(&second_source, b"second").unwrap();
        let mut db = EpubCache::open_at(root.path()).unwrap();
        publish_test_generation(&mut db, root.path(), &first_source);
        publish_test_generation(&mut db, root.path(), &second_source);
        let pinned = Mutex::new(HashMap::new());
        let first_read = resolve_epub_at(&first_source, root.path(), &pinned).unwrap();
        let second_read = resolve_epub_at(&second_source, root.path(), &pinned).unwrap();
        let first = PdfEnumerateKey::new(first_read.read_path.as_path(), None);
        let second = PdfEnumerateKey::new(second_read.read_path.as_path(), None);
        assert_ne!(first, second);
        let coordinator = Arc::new(PdfEnumerateCoordinator::default());
        let (_a, a) = coordinator.subscribe(first);
        let (_b, b) = coordinator.subscribe(second);
        assert!(matches!(a, PdfEnumerateAdmission::Start(_)));
        assert!(matches!(b, PdfEnumerateAdmission::Start(_)));

        let pdf = PdfEnumerateKey::new(Path::new(r"C:\books\same.pdf"), None);
        let (_a, a) = coordinator.subscribe(pdf.clone());
        let (_b, b) = coordinator.subscribe(pdf);
        assert!(matches!(a, PdfEnumerateAdmission::Start(_)));
        assert!(matches!(b, PdfEnumerateAdmission::JoinedRunning));

        let with_direction = PdfEnumerateKey::with_options(
            Path::new(r"C:\books\same.pdf"),
            None,
            EnumerateOptions {
                want_direction: true,
            },
        );
        let (_c, c) = coordinator.subscribe(with_direction.clone());
        assert!(matches!(c, PdfEnumerateAdmission::Start(_)));
        let (_d, d) = coordinator.subscribe(with_direction);
        assert!(matches!(d, PdfEnumerateAdmission::JoinedRunning));
    }

    #[test]
    fn navigation_preflight_cancel_releases_last_waiter_and_pool_request() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("cancel.pdf");
        let pool = TestPdfEnumeratePool::new(&path);
        let cancel = Arc::new(NavigationPreflightCancel::new());
        let worker_cancel = Arc::clone(&cancel);
        let worker_path = path.clone();
        let worker = std::thread::spawn(move || {
            enumerate_pages_for_navigation(
                &worker_path,
                None,
                &worker_cancel,
                EnumerateOptions::default(),
            )
        });
        let job = pool.take();
        assert_eq!(job.priority(), JobPriority::Critical);
        cancel.cancel();
        assert_eq!(
            worker.join().unwrap().unwrap_err().kind(),
            std::io::ErrorKind::Interrupted
        );
        assert!(
            job.cancelled(),
            "last waiter must cancel the queued pool request"
        );
        let key = PdfEnumerateKey::new(&path, None);
        assert!(
            !pdf_enumerate_coordinator()
                .state
                .lock()
                .unwrap()
                .running
                .contains_key(&key)
        );
        // A replacement must not join the cancelled request, and a late old completion
        // must not consume the replacement's coordinator entry.
        let replacement = enumerate_pages_async(&path, None);
        let next = pool.take();
        job.complete(9);
        assert!(matches!(
            replacement.rx.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        next.complete(1);
        assert_eq!(
            replacement
                .rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap()
                .unwrap()
                .pages
                .len(),
            1
        );
    }

    #[test]
    fn navigation_preflight_cancel_preserves_another_navigation_waiter() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("shared.pdf");
        let pool = TestPdfEnumeratePool::new(&path);
        let cancel = Arc::new(NavigationPreflightCancel::new());
        let worker_cancel = Arc::clone(&cancel);
        let worker_path = path.clone();
        let worker = std::thread::spawn(move || {
            enumerate_pages_for_navigation(
                &worker_path,
                Some("secret"),
                &worker_cancel,
                EnumerateOptions {
                    want_direction: true,
                },
            )
        });
        let job = pool.take();
        let sibling = enumerate_pages_async_with_options(
            &path,
            Some("secret"),
            EnumerateOptions {
                want_direction: true,
            },
        );
        let key = PdfEnumerateKey::with_options(
            &path,
            Some("secret"),
            EnumerateOptions {
                want_direction: true,
            },
        );
        assert_eq!(
            pdf_enumerate_coordinator().state.lock().unwrap().running[&key]
                .waiters
                .len(),
            2
        );
        cancel.cancel();
        assert_eq!(
            worker.join().unwrap().unwrap_err().kind(),
            std::io::ErrorKind::Interrupted
        );
        assert!(!job.cancelled());
        assert_eq!(
            pdf_enumerate_coordinator().state.lock().unwrap().running[&key]
                .waiters
                .len(),
            1
        );
        job.complete(2);
        assert_eq!(
            sibling
                .rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap()
                .unwrap()
                .pages
                .len(),
            2
        );
    }

    #[test]
    fn navigation_preflight_cancel_before_registration_does_not_enqueue() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("cancelled.pdf");
        let pool = TestPdfEnumeratePool::new(&path);
        let cancel = NavigationPreflightCancel::new();
        cancel.cancel();
        let result =
            enumerate_pages_for_navigation(&path, None, &cancel, EnumerateOptions::default());
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::Interrupted);
        assert!(pool.pool.queue.0.lock().unwrap().critical.is_empty());
    }

    #[test]
    fn navigation_preflight_preserves_epub_generation_and_typed_errors() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("book.epub");
        for failure in [
            PdfReadError::NotConverted,
            PdfReadError::EpubUnavailable {
                reason: Arc::from("unavailable"),
            },
        ] {
            let _failure = fail_epub_for_test(&source, failure.clone());
            let result = enumerate_pages_for_navigation(
                &source,
                None,
                &NavigationPreflightCancel::new(),
                EnumerateOptions::default(),
            );
            let error = result.unwrap_err();
            assert_eq!(error.kind(), failure.kind());
            assert!(matches!(
                (typed_read_error(&error).unwrap(), failure),
                (PdfReadError::NotConverted, PdfReadError::NotConverted)
                    | (
                        PdfReadError::EpubUnavailable { .. },
                        PdfReadError::EpubUnavailable { .. }
                    )
            ));
        }
        let _pin = pin_epub_with_direction_for_test(&source, 77, 123, PdfReadingDirection::R2L);
        let read = resolve_read_target(&source).unwrap();
        let pool = TestPdfEnumeratePool::new(read.read_path.as_path());
        let worker_source = source.clone();
        let worker = std::thread::spawn(move || {
            enumerate_pages_for_navigation(
                &worker_source,
                None,
                &NavigationPreflightCancel::new(),
                EnumerateOptions {
                    want_direction: true,
                },
            )
        });
        let job = pool.take();
        assert_eq!(job.priority(), JobPriority::Critical);
        // Exercise the actual UI async entrance, with the same scoped test pin
        // as the background preflight; do not bypass its source resolution.
        let sibling = enumerate_pages_async_with_options(
            &source,
            None,
            EnumerateOptions {
                want_direction: true,
            },
        );
        job.complete(1);
        let result = worker.join().unwrap().unwrap();
        assert_eq!(result.direction, Some(PdfReadingDirection::R2L));
        assert!(matches!(
            result.stamp,
            Some(DocumentStamp::Generation {
                id: 77,
                pdf_size: 123
            })
        ));
        assert_eq!(
            sibling
                .rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap()
                .unwrap()
                .direction,
            result.direction
        );
    }

    #[test]
    fn section1067_async_epub_test_pin_preserves_generation_and_errors() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("async.epub");
        let _pin = pin_epub_with_direction_for_test(&source, 10673, 123, PdfReadingDirection::R2L);
        let read = resolve_read_target(&source).unwrap();
        let pool = TestPdfEnumeratePool::new(read.read_path.as_path());
        // Do not initialize or replace the process-global EPUB gate for a fixture.
        // Like background resolution, the async seam must preserve injected errors
        // even when a test generation is pinned.
        for failure in [
            PdfReadError::NotConverted,
            PdfReadError::EpubUnavailable {
                reason: Arc::from("section1067 injected unavailable"),
            },
        ] {
            let _failure = fail_epub_for_test(&source, failure.clone());
            let handle =
                enumerate_pages_async_with_options(&source, None, EnumerateOptions::default());
            let error = handle
                .rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap()
                .unwrap_err();
            assert!(matches!(
                (&error, &failure),
                (PdfReadError::NotConverted, PdfReadError::NotConverted)
                    | (
                        PdfReadError::EpubUnavailable { .. },
                        PdfReadError::EpubUnavailable { .. }
                    )
            ));
        }
        let handle = enumerate_pages_async_with_options(&source, None, EnumerateOptions::default());
        pool.take().complete(2);
        let result = handle
            .rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap()
            .unwrap();
        assert_eq!(result.pages.len(), 2);
        assert_eq!(result.direction, Some(PdfReadingDirection::R2L));
        assert!(matches!(
            result.stamp,
            Some(DocumentStamp::Generation {
                id: 10673,
                pdf_size: 123
            })
        ));
    }

    #[test]
    fn enumerate_pdf_app_handoff_joins_before_previous_handle_is_dropped() {
        let logical = Path::new("same.pdf");
        let mut issued = Vec::new();

        let first = enumerate_pages_async_with_options_start(
            logical,
            None,
            EnumerateOptions::default(),
            |work| issued.push(work),
        );
        let second = enumerate_pages_async_with_options_start(
            logical,
            None,
            EnumerateOptions::default(),
            |work| issued.push(work),
        );
        assert_eq!(issued.len(), 1, "only one worker request is issued");
        let work = issued.pop().unwrap();
        let second_request_id = second.lease.lock().unwrap().as_ref().unwrap().request_id;
        assert_eq!(second_request_id, work.start.request_id);

        // App installs the new handle before dropping its previous handle.
        drop(first);
        assert!(!work.start.source_cancel.load(Ordering::Relaxed));
        work.coordinator.complete(
            &work.key,
            work.start.request_id,
            Ok(PdfEnumerateResult::from(vec![])),
        );
        assert!(second.rx.recv().unwrap().is_ok());
    }

    #[test]
    fn enumerate_typed_failures_reach_every_waiter() {
        for failure in [PdfReadError::NotConverted, PdfReadError::PasswordRequired] {
            let coordinator = Arc::new(PdfEnumerateCoordinator::default());
            let key = PdfEnumerateKey::new(Path::new("same.pdf"), None);
            let (first, admission) = coordinator.subscribe(key.clone());
            let (second, joined) = coordinator.subscribe(key.clone());
            assert!(matches!(joined, PdfEnumerateAdmission::JoinedRunning));
            let PdfEnumerateAdmission::Start(start) = admission else {
                panic!("expected start")
            };
            coordinator.complete(&key, start.request_id, Err(failure.clone()));
            for handle in [first, second] {
                let received = handle.rx.recv().unwrap().unwrap_err();
                assert!(matches!(
                    (&failure, received),
                    (PdfReadError::NotConverted, PdfReadError::NotConverted)
                        | (
                            PdfReadError::PasswordRequired,
                            PdfReadError::PasswordRequired
                        )
                ));
            }
        }
    }

    #[test]
    fn enumerate_admission_cancelled_ui_starts_for_joined_preflight() {
        for drop_ui in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join("joined.pdf");
            let pool = TestPdfEnumeratePool::new(&path);
            let (ui, task) = pending_enumerate_admission(&path);
            let mut ui = Some(ui);
            let cancel = Arc::new(NavigationPreflightCancel::new());
            let mut preflight = None;
            run_pdf_enumerate_admission_before_start(task, || {
                let worker_path = path.clone();
                let worker_cancel = Arc::clone(&cancel);
                preflight = Some(std::thread::spawn(move || {
                    enumerate_pages_for_navigation(
                        &worker_path,
                        None,
                        &worker_cancel,
                        EnumerateOptions::default(),
                    )
                }));
                let coordinator = pdf_enumerate_coordinator();
                let key = PdfEnumerateKey::new(&path, None);
                let (state, _) = coordinator
                    .registered
                    .wait_timeout_while(
                        coordinator.state.lock().unwrap(),
                        std::time::Duration::from_secs(5),
                        |state| {
                            state
                                .running
                                .get(&key)
                                .is_none_or(|running| running.waiters.len() != 2)
                        },
                    )
                    .unwrap();
                assert_eq!(
                    state.running[&key].waiters.len(),
                    2,
                    "preflight must join before UI cancellation"
                );
                drop(state);
                if drop_ui {
                    drop(ui.take());
                } else {
                    ui.as_ref().unwrap().cancel();
                }
            });
            let job = pool.take();
            assert_eq!(job.priority(), JobPriority::Critical);
            assert!(!job.cancelled());
            job.complete(2);
            assert_eq!(preflight.unwrap().join().unwrap().unwrap().pages.len(), 2);
            if let Some(ui) = ui {
                assert_eq!(
                    ui.rx.recv().unwrap().unwrap_err().kind(),
                    std::io::ErrorKind::Interrupted
                );
            }
        }
    }

    #[test]
    fn enumerate_admission_cancelled_ui_starts_for_joined_ui() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("joined-ui.pdf");
        let pool = TestPdfEnumeratePool::new(&path);
        let (ui, task) = pending_enumerate_admission(&path);
        let mut sibling = None;
        run_pdf_enumerate_admission_before_start(task, || {
            sibling = Some(enumerate_pages_async(&path, None));
            ui.cancel();
        });
        let job = pool.take();
        assert!(!job.cancelled());
        job.complete(1);
        assert_eq!(
            sibling
                .unwrap()
                .rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap()
                .unwrap()
                .pages
                .len(),
            1
        );
        assert_eq!(
            ui.rx.recv().unwrap().unwrap_err().kind(),
            std::io::ErrorKind::Interrupted
        );
    }

    #[test]
    fn enumerate_admission_last_ui_cancel_does_not_enqueue() {
        for drop_ui in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join("last.pdf");
            let pool = TestPdfEnumeratePool::new(&path);
            let (ui, task) = pending_enumerate_admission(&path);
            let mut ui = Some(ui);
            run_pdf_enumerate_admission_before_start(task, || {
                if drop_ui {
                    drop(ui.take());
                } else {
                    ui.as_ref().unwrap().cancel();
                }
            });
            let q = pool.pool.queue.0.lock().unwrap();
            assert!(q.critical.is_empty() && q.high_normal.is_empty() && q.normal.is_empty());
            assert!(
                !pdf_enumerate_coordinator()
                    .state
                    .lock()
                    .unwrap()
                    .running
                    .contains_key(&PdfEnumerateKey::new(&path, None))
            );
            if let Some(ui) = ui {
                assert_eq!(
                    ui.rx.recv().unwrap().unwrap_err().kind(),
                    std::io::ErrorKind::Interrupted
                );
            }
        }
    }

    fn pending_enumerate_admission(path: &Path) -> (PdfEnumerateHandle, PdfEnumerateAdmissionTask) {
        let (reply, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let lease = Arc::new(Mutex::new(None));
        (
            PdfEnumerateHandle {
                cancel: Arc::clone(&cancel),
                rx,
                lease: Arc::clone(&lease),
            },
            PdfEnumerateAdmissionTask {
                logical: path.to_owned(),
                password: None,
                options: EnumerateOptions::default(),
                cancel,
                lease,
                reply,
            },
        )
    }

    #[test]
    fn enumerate_cancel_before_registration_completes_receiver() {
        let (tx, rx) = mpsc::channel();
        run_pdf_enumerate_admission(PdfEnumerateAdmissionTask {
            logical: PathBuf::from("unconverted.epub"),
            password: None,
            options: EnumerateOptions::default(),
            cancel: Arc::new(AtomicBool::new(true)),
            lease: Arc::new(Mutex::new(None)),
            reply: tx,
        });
        assert_eq!(
            rx.recv().unwrap().unwrap_err().kind(),
            std::io::ErrorKind::Interrupted
        );
    }

    pub(super) fn minimal_direction_pdf_for_probe() -> Vec<u8> {
        minimal_direction_pdf(None)
    }

    fn minimal_direction_pdf(direction: Option<&str>) -> Vec<u8> {
        let viewer = direction.map_or(String::new(), |value| {
            format!("/ViewerPreferences << /Direction /{value} >>")
        });
        let objects = [
            format!("<< /Type /Catalog /Pages 2 0 R {viewer} >>"),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 72 72] >>".into(),
        ];
        let mut bytes = b"%PDF-1.4\n".to_vec();
        let mut offsets = vec![0];
        for (index, object) in objects.iter().enumerate() {
            offsets.push(bytes.len());
            bytes.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", index + 1).as_bytes());
        }
        let xref = bytes.len();
        bytes.extend_from_slice(b"xref\n0 4\n0000000000 65535 f \n");
        for offset in offsets.into_iter().skip(1) {
            bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        bytes.extend_from_slice(
            format!("trailer\n<< /Root 1 0 R /Size 4 >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
        );
        bytes
    }

    #[test]
    fn pdf_enumerate_direction_comes_from_viewer_preferences() {
        assert_eq!(
            parse_pdf_direction_name(Some("R2L")),
            Some(PdfReadingDirection::R2L)
        );
        assert_eq!(parse_pdf_direction_name(None), None);
        assert_eq!(
            parse_epub_direction_name("rtl"),
            Some(PdfReadingDirection::R2L)
        );
        assert_eq!(
            parse_epub_direction_name("ltr"),
            Some(PdfReadingDirection::L2R)
        );
        assert_eq!(parse_epub_direction_name("default"), None);
        let dll = Path::new("vendor/pdfium/bin");
        let bindings = Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(
            dll.to_str().unwrap(),
        ))
        .unwrap();
        let pdfium = Pdfium::new(bindings);
        let mut cache = PdfDocumentCache::new(&pdfium);
        let root = tempfile::tempdir().unwrap();
        for (name, direction, expected) in [
            ("rtl.pdf", Some("R2L"), Some(PdfReadingDirection::R2L)),
            ("plain.pdf", None, None),
        ] {
            let path = root.path().join(name);
            fs::write(&path, minimal_direction_pdf(direction)).unwrap();
            let response = ipc_enumerate(
                &mut cache,
                &path,
                None,
                EnumerateOptions {
                    want_direction: true,
                },
            )
            .unwrap();
            let result = PdfWorkerPool::parse_enumerate_response(&response).unwrap();
            assert_eq!(result.pages.len(), 1);
            assert_eq!(result.direction, expected);

            let response = ipc_enumerate_with_direction_reader(
                &mut cache,
                &path,
                None,
                EnumerateOptions::default(),
                || panic!("false must not open the PDF for direction"),
            )
            .unwrap();
            let result = PdfWorkerPool::parse_enumerate_response(&response).unwrap();
            assert_eq!(result.pages.len(), 1);
            assert_eq!(result.direction, None);
        }
    }

    #[test]
    fn enumerate_direction_flag_round_trips_and_rejects_invalid_values() {
        let path = resolved_test_path(Path::new("book.pdf"));
        let plain = encode_enumerate_request(&path, None, EnumerateOptions::default());
        let requested = encode_enumerate_request(
            &path,
            None,
            EnumerateOptions {
                want_direction: true,
            },
        );
        assert_eq!(requested.len(), plain.len() + 1);
        assert!(matches!(
            decode_request(&plain).unwrap(),
            DecodedRequest::Enumerate {
                options: EnumerateOptions {
                    want_direction: false
                },
                ..
            }
        ));
        assert!(matches!(
            decode_request(&requested).unwrap(),
            DecodedRequest::Enumerate {
                options: EnumerateOptions {
                    want_direction: true
                },
                ..
            }
        ));
        let mut invalid = requested;
        *invalid.last_mut().unwrap() = 2;
        assert!(decode_request(&invalid).is_err());
    }

    static CONFIGURED_POOL_SIZE_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn enumerate_test_key(path: &str, password: Option<&str>) -> PdfEnumerateKey {
        PdfEnumerateKey::new(Path::new(path), password)
    }

    fn enumerate_test_pages() -> Vec<PdfPageEntry> {
        vec![
            PdfPageEntry {
                page_num: 0,
                mtime: 10,
                file_size: 200,
            },
            PdfPageEntry {
                page_num: 1,
                mtime: 10,
                file_size: 200,
            },
        ]
    }

    fn expect_enumerate_start(admission: PdfEnumerateAdmission) -> PdfEnumerateStart {
        match admission {
            PdfEnumerateAdmission::Start(start) => start,
            PdfEnumerateAdmission::JoinedRunning => panic!("expected a new enumerate request"),
        }
    }

    #[test]
    fn enumerate_coalesces_same_key_into_one_request_and_broadcasts_result() {
        let coordinator = Arc::new(PdfEnumerateCoordinator::default());
        let key = enumerate_test_key(r"C:\Books\same.pdf", Some("secret"));
        let (first, first_admission) = coordinator.subscribe(key.clone());
        let start = expect_enumerate_start(first_admission);
        let mut pool_request_count = 1;

        let (second, second_admission) = coordinator.subscribe(key.clone());
        if matches!(&second_admission, PdfEnumerateAdmission::Start(_)) {
            pool_request_count += 1;
        }
        assert!(matches!(
            second_admission,
            PdfEnumerateAdmission::JoinedRunning
        ));
        assert_eq!(pool_request_count, 1);

        let expected = enumerate_test_pages();
        coordinator.complete(&key, start.request_id, Ok(expected.clone().into()));
        assert_eq!(first.rx.recv().unwrap().unwrap().pages, expected);
        assert_eq!(second.rx.recv().unwrap().unwrap().pages, expected);
    }

    #[test]
    fn enumerate_dropping_one_waiter_keeps_source_and_other_result_alive() {
        let coordinator = Arc::new(PdfEnumerateCoordinator::default());
        let key = enumerate_test_key("same.pdf", None);
        let (first, first_admission) = coordinator.subscribe(key.clone());
        let start = expect_enumerate_start(first_admission);
        let (second, second_admission) = coordinator.subscribe(key.clone());
        assert!(matches!(
            second_admission,
            PdfEnumerateAdmission::JoinedRunning
        ));

        drop(first);
        assert!(!start.source_cancel.load(Ordering::Relaxed));

        let expected = enumerate_test_pages();
        coordinator.complete(&key, start.request_id, Ok(expected.clone().into()));
        assert_eq!(second.rx.recv().unwrap().unwrap().pages, expected);
    }

    #[test]
    fn enumerate_cancels_source_only_after_all_waiters_drop() {
        let coordinator = Arc::new(PdfEnumerateCoordinator::default());
        let key = enumerate_test_key("same.pdf", None);
        let (first, first_admission) = coordinator.subscribe(key.clone());
        let start = expect_enumerate_start(first_admission);
        let (second, second_admission) = coordinator.subscribe(key.clone());
        assert!(matches!(
            second_admission,
            PdfEnumerateAdmission::JoinedRunning
        ));

        drop(first);
        assert!(!start.source_cancel.load(Ordering::Relaxed));
        drop(second);
        assert!(start.source_cancel.load(Ordering::Relaxed));
        assert!(!coordinator.state.lock().unwrap().running.contains_key(&key));
    }

    #[test]
    fn enumerate_explicit_cancel_only_removes_that_waiter() {
        let coordinator = Arc::new(PdfEnumerateCoordinator::default());
        let key = enumerate_test_key("same.pdf", None);
        let (first, first_admission) = coordinator.subscribe(key.clone());
        let start = expect_enumerate_start(first_admission);
        let (second, second_admission) = coordinator.subscribe(key.clone());
        assert!(matches!(
            second_admission,
            PdfEnumerateAdmission::JoinedRunning
        ));

        first.cancel();
        assert!(first.cancel.load(Ordering::Relaxed));
        assert!(!start.source_cancel.load(Ordering::Relaxed));

        let expected = enumerate_test_pages();
        coordinator.complete(&key, start.request_id, Ok(expected.clone().into()));
        assert_eq!(second.rx.recv().unwrap().unwrap().pages, expected);
    }

    #[test]
    fn enumerate_uses_password_as_part_of_coalescing_key() {
        let coordinator = Arc::new(PdfEnumerateCoordinator::default());
        let first_key = enumerate_test_key("same.pdf", Some("first"));
        let second_key = enumerate_test_key("same.pdf", Some("second"));
        let (_first, first_admission) = coordinator.subscribe(first_key);
        let (_second, second_admission) = coordinator.subscribe(second_key);

        assert!(matches!(first_admission, PdfEnumerateAdmission::Start(_)));
        assert!(matches!(second_admission, PdfEnumerateAdmission::Start(_)));
    }

    #[test]
    fn enumerate_cancelled_running_request_is_replaced_explicitly() {
        let coordinator = Arc::new(PdfEnumerateCoordinator::default());
        let key = enumerate_test_key("same.pdf", None);
        let (first, first_admission) = coordinator.subscribe(key.clone());
        let first_start = expect_enumerate_start(first_admission);
        first_start.source_cancel.store(true, Ordering::Relaxed);

        let (second, second_admission) = coordinator.subscribe(key.clone());
        let second_start = expect_enumerate_start(second_admission);
        assert_eq!(
            second_start.reason,
            PdfEnumerateStartReason::PreviousRequestCancelled
        );
        assert_ne!(first_start.request_id, second_start.request_id);
        assert_eq!(
            first.rx.recv().unwrap().unwrap_err().kind(),
            std::io::ErrorKind::Interrupted
        );

        // 旧 request の late completion は新 request の待ち手へ配らない。
        coordinator.complete(
            &key,
            first_start.request_id,
            Ok(vec![PdfPageEntry {
                page_num: 99,
                mtime: 0,
                file_size: 0,
            }]
            .into()),
        );
        assert!(matches!(
            second.rx.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));

        let expected = enumerate_test_pages();
        coordinator.complete(&key, second_start.request_id, Ok(expected.clone().into()));
        assert_eq!(second.rx.recv().unwrap().unwrap().pages, expected);
    }

    fn document_cache_key(
        path: &str,
        password: Option<&str>,
        mtime_secs: u64,
        file_size: u64,
    ) -> PdfDocumentCacheKey {
        PdfDocumentCacheKey {
            path: PathBuf::from(path),
            password: password.map(|value| value.to_owned().into_boxed_str()),
            modified: std::time::UNIX_EPOCH + std::time::Duration::from_secs(mtime_secs),
            file_size,
        }
    }

    fn test_document_identity(path: &str, password: Option<&str>) -> PdfDocumentIdentity {
        PdfDocumentIdentity {
            path: resolved_test_path(Path::new(path)),
            password: password.map(|value| value.to_owned().into_boxed_str()),
        }
    }

    #[test]
    fn document_cache_reuses_only_an_identical_key() {
        let cached = document_cache_key("a.pdf", Some("secret"), 10, 100);
        assert!(should_reuse_pdf_document(Some(&cached), Some(&cached)));

        for changed in [
            document_cache_key("b.pdf", Some("secret"), 10, 100),
            document_cache_key("a.pdf", Some("secret"), 11, 100),
            document_cache_key("a.pdf", Some("secret"), 10, 101),
            document_cache_key("a.pdf", Some("other"), 10, 100),
        ] {
            assert!(!should_reuse_pdf_document(Some(&cached), Some(&changed)));
        }
    }

    #[test]
    fn document_cache_does_not_reuse_after_stat_failure() {
        let cached = document_cache_key("deleted.pdf", None, 10, 100);
        assert!(!should_reuse_pdf_document(Some(&cached), None));
    }

    #[test]
    fn all_document_requests_decode_to_the_same_scheduling_identity() {
        let path = resolved_test_path(Path::new(r"C:\Books\same.pdf"));
        let password = Some("secret");
        let expected = test_document_identity(r"C:\Books\same.pdf", password);
        let requests = [
            encode_enumerate_request(&path, password, EnumerateOptions::default()),
            encode_render_request(&path, 3, PdfRenderTarget::LongEdge(800), password, false),
            encode_get_info_request(&path, password),
            encode_analyze_page_request(&path, 3, password),
        ];

        for request in requests {
            let decoded = decode_request(&request).unwrap();
            assert_eq!(
                pdf_document_identity(&decoded, &path),
                Some(expected.clone())
            );
        }
    }

    #[test]
    fn open_request_round_trip_preserves_document_identity() {
        let path = resolved_test_path(Path::new(r"C:\Books\open.pdf"));
        let request = encode_open_request(&path, Some("secret"));
        let decoded = decode_request(&request).unwrap();

        assert!(matches!(
            &decoded,
            DecodedRequest::Open { path, password }
                if path == Path::new(r"C:\Books\open.pdf")
                    && password.as_deref() == Some("secret")
        ));
        assert_eq!(
            pdf_document_identity(&decoded, &path),
            Some(test_document_identity(r"C:\Books\open.pdf", Some("secret")))
        );
    }

    #[test]
    fn pdf_worker_command_inherits_the_parent_data_directory() {
        let command = pdf_worker_command(
            Path::new(r"C:\miv\mimageviewer-core.exe"),
            Path::new(r"C:\isolated\miv-data"),
        );
        let args = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(
            args,
            [PDF_WORKER_ARG, "--data-dir", r"C:\isolated\miv-data"]
        );
    }

    #[test]
    fn pdf_worker_readiness_requires_the_expected_data_directory() {
        let ready = format!(
            r#"{PDF_WORKER_READY_PREFIX}
C:\isolated\miv-data"#
        );
        assert!(validate_worker_ready(ready.as_bytes(), r"C:\isolated\miv-data").is_ok());
        assert!(validate_worker_ready(ready.as_bytes(), r"C:\other-data").is_err());
        assert!(validate_worker_ready(b"not-ready", r"C:\isolated\miv-data").is_err());
    }

    #[test]
    fn password_required_marker_survives_the_worker_protocol() {
        let error = std::io::Error::other(format!("worker error: {PDF_PASSWORD_REQUIRED_MARKER}"));
        assert!(is_password_required_error(&error));
        assert!(!is_password_required_error(&std::io::Error::other(
            "broken document"
        )));
    }

    fn vector_target() -> PdfPageContentType {
        PdfPageContentType::Vector
    }

    #[test]
    fn display_target_uses_physical_pixels_for_monitor_and_window_dpi() {
        let monitor =
            PdfDisplayTarget::from_logical_size(3840.0, 2160.0, 1.0, PdfDisplayFitMode::Page);
        let scaled_monitor =
            PdfDisplayTarget::from_logical_size(1920.0, 1080.0, 2.0, PdfDisplayFitMode::Page);
        assert_eq!(monitor, scaled_monitor);
        assert_eq!(
            display_render_long_edge(monitor, 595.0, 842.0, false, vector_target()),
            2376
        );

        let window =
            PdfDisplayTarget::from_logical_size(1200.0, 800.0, 1.5, PdfDisplayFitMode::Page);
        assert_eq!(
            display_render_long_edge(window, 600.0, 900.0, false, vector_target()),
            1320
        );
    }

    #[test]
    fn pdf_render_target_chooses_near_cap_dimensions_with_low_aspect_error() {
        for (width, height, target) in [
            (1643.0, 2375.0, 473.0),
            (1024.0, 1536.0, 512.0),
            (896.0, 1120.0, 512.0),
        ] {
            let (render_w, render_h) = fit_to_target(width, height, target);
            let source_ratio = f64::from(width / height);
            let render_ratio = f64::from(render_w / render_h);
            let relative_error = ((render_ratio / source_ratio) - 1.0).abs();

            assert!(render_w <= target && render_h <= target);
            assert!(
                relative_error <= 0.0005,
                "{width}x{height} -> {render_w}x{render_h}: {relative_error:.6}"
            );
        }
    }

    #[test]
    fn pdf_render_target_cache_match_uses_the_workers_integer_dimensions() {
        for (points, target) in [
            ((600.0, 900.0), 1702),
            ((1643.0, 2375.0), 473),
            ((1.0, 160.0), 256),
            ((1.0, 5000.0), 8192),
        ] {
            let layout = PdfPageSizePoints {
                width: points.0,
                height: points.1,
            }
            .catalog_layout_dims()
            .unwrap();
            let (w, h) = fit_to_target(points.0, points.1, target as f32);
            let dims = render_dimensions_for_layout(target, layout);
            assert_eq!((w as u32, h as u32), dims);
            assert!(raster_matches_render_target(
                dims.0.max(dims.1),
                target,
                Some(layout)
            ));
            assert!(!raster_matches_render_target(
                dims.0.max(dims.1) / 2,
                target,
                Some(layout)
            ));
        }
        assert!(!raster_matches_render_target(160, 256, None));
        assert!(raster_matches_render_target(256, 256, None));
        assert!(!raster_matches_render_target(
            512,
            256,
            Some((1000, 160_000))
        ));
    }

    #[test]
    fn display_target_never_exceeds_raster_native_or_global_limit() {
        let viewport = PdfDisplayTarget {
            width_px: 7680,
            height_px: 4320,
            fit_mode: PdfDisplayFitMode::Width,
        };
        assert_eq!(
            display_render_long_edge(
                viewport,
                600.0,
                900.0,
                false,
                PdfPageContentType::Raster { w: 824, h: 1200 },
            ),
            1200
        );
        assert_eq!(
            display_render_long_edge(viewport, 100.0, 10_000.0, false, vector_target()),
            PDF_RENDER_MAX_LONG_PX
        );
    }

    #[test]
    fn display_target_accounts_for_quarter_turn_rotation() {
        let viewport = PdfDisplayTarget {
            width_px: 1600,
            height_px: 900,
            fit_mode: PdfDisplayFitMode::Page,
        };
        let normal = display_render_long_edge(viewport, 600.0, 900.0, false, vector_target());
        let rotated = display_render_long_edge(viewport, 600.0, 900.0, true, vector_target());
        assert_eq!(normal, 990);
        assert_eq!(rotated, 1485);
    }

    #[test]
    fn display_target_raises_resolution_for_visible_trim_bbox() {
        let viewport = PdfDisplayTarget {
            width_px: 3840,
            height_px: 2160,
            fit_mode: PdfDisplayFitMode::Page,
        };
        assert_eq!(
            display_render_long_edge_for_content_bbox(
                viewport,
                595.0,
                842.0,
                false,
                vector_target(),
                0.8,
                0.5,
            ),
            4752
        );
    }

    #[test]
    fn original_size_path_never_drops_below_previous_long_edge() {
        let viewport = PdfDisplayTarget {
            width_px: 1920,
            height_px: 1080,
            fit_mode: PdfDisplayFitMode::Original,
        };
        assert_eq!(
            display_render_long_edge(viewport, 600.0, 900.0, false, vector_target()),
            4096
        );
    }

    #[test]
    fn zoom_rerender_scales_from_display_base_and_keeps_caps() {
        assert_eq!(zoom_render_long_edge(2376, 1.5, None), 3564);
        assert_eq!(zoom_render_long_edge(6000, 2.0, None), 8192);
        assert_eq!(zoom_render_long_edge(2376, 2.0, Some(3000)), 3000);
        assert_eq!(zoom_render_long_edge(120, 1.0, Some(120)), 120);
    }

    #[test]
    fn canonical_pdf_target_is_native_long_edge_with_the_existing_cap() {
        assert_eq!(
            canonical_pdf_raster_long_edge(PdfPageContentType::Vector),
            None
        );
        assert_eq!(
            canonical_pdf_raster_long_edge(PdfPageContentType::Raster { w: 824, h: 1200 }),
            Some(1200)
        );
        assert_eq!(
            canonical_pdf_raster_long_edge(PdfPageContentType::Raster { w: 100, h: 200 }),
            Some(200)
        );
        assert_eq!(
            canonical_pdf_raster_long_edge(PdfPageContentType::Raster { w: 9000, h: 10_000 }),
            Some(PDF_RENDER_MAX_LONG_PX)
        );
    }

    #[test]
    fn canonical_pdf_vector_never_invokes_the_renderer() {
        let page = render_page_canonical_raster_with(PdfPageContentType::Vector, |_| {
            panic!("vector canonical input must not be rasterized")
        })
        .unwrap();
        assert!(matches!(page, CanonicalPdfPage::Vector));
    }

    #[test]
    fn canonical_pdf_raster_uses_the_exact_native_target_and_identity() {
        let mut targets = Vec::new();
        let page = render_page_canonical_raster_with(
            PdfPageContentType::Raster { w: 824, h: 1200 },
            |target| {
                targets.push(target);
                Ok(RenderResult {
                    image: image::DynamicImage::new_rgba8(824, 1200),
                    content_type: PdfPageContentType::Raster { w: 824, h: 1200 },
                    page_count: 17,
                    page_size_points: PdfPageSizePoints {
                        width: 612.0,
                        height: 792.0,
                    },
                })
            },
        )
        .unwrap();

        assert_eq!(targets, vec![1200]);
        let CanonicalPdfPage::Raster {
            image,
            native_dims,
            page_count,
        } = page
        else {
            panic!("raster canonical input should return a raster")
        };
        assert_eq!((image.width(), image.height()), (824, 1200));
        assert_eq!(native_dims, [824, 1200]);
        assert_eq!(page_count, 17);
    }

    #[test]
    fn canonical_pdf_raster_recomputes_once_from_the_rendered_snapshot() {
        let mut targets = Vec::new();
        let page = render_page_canonical_raster_with(
            PdfPageContentType::Raster { w: 824, h: 1200 },
            |target| {
                targets.push(target);
                Ok(RenderResult {
                    image: image::DynamicImage::new_rgba8(1000, 2000),
                    content_type: PdfPageContentType::Raster { w: 1000, h: 2000 },
                    page_count: 3,
                    page_size_points: PdfPageSizePoints {
                        width: 612.0,
                        height: 792.0,
                    },
                })
            },
        )
        .unwrap();

        assert_eq!(targets, vec![1200, 2000]);
        assert!(matches!(
            page,
            CanonicalPdfPage::Raster {
                native_dims: [1000, 2000],
                page_count: 3,
                ..
            }
        ));
    }

    #[test]
    fn display_render_request_ipc_roundtrip_preserves_viewport_and_fit() {
        let viewport = PdfDisplayTarget {
            width_px: 3840,
            height_px: 2160,
            fit_mode: PdfDisplayFitMode::Height,
        };
        let encoded = encode_render_request(
            &resolved_test_path(Path::new("sample.pdf")),
            7,
            PdfRenderTarget::Display {
                viewport,
                swap_page_axes: true,
            },
            Some("secret"),
            true,
        );
        match decode_request(&encoded).unwrap() {
            DecodedRequest::Render {
                page_num,
                target:
                    PdfRenderTarget::Display {
                        viewport: actual,
                        swap_page_axes,
                    },
                password,
                collect_metrics,
                ..
            } => {
                assert_eq!(page_num, 7);
                assert_eq!(actual, viewport);
                assert!(swap_page_axes);
                assert_eq!(password.as_deref(), Some("secret"));
                assert!(collect_metrics);
            }
            _ => panic!("unexpected decoded request"),
        }
    }

    #[test]
    fn render_metrics_frame_roundtrip_preserves_worker_breakdown() {
        let metrics = WorkerRenderMetrics {
            open_us: 105_000,
            page_us: 25_000,
            render_us: 280_000,
            doc_reused: true,
            serialize_us: 12_000,
            write_us: 220_000,
            response_bytes: 186_000_030,
            wire_bytes: 186_000_034,
            write_calls: 2,
            flush_calls: 1,
        };
        let encoded = encode_worker_render_metrics(metrics);
        assert_eq!(encoded.len(), RENDER_METRICS_LEN);
        assert_eq!(decode_worker_render_metrics(&encoded).unwrap(), metrics);

        let mut truncated = encoded;
        truncated.pop();
        assert!(decode_worker_render_metrics(&truncated).is_err());
    }

    #[test]
    fn framed_write_and_pipe_read_counters_preserve_payload() {
        let payload = vec![0x0a, 0x55, 0xaa, 0xff];
        let mut writer = CountingWriter::new(Vec::new());
        write_msg(&mut writer, &payload).unwrap();
        let write = writer.snapshot();
        assert_eq!(write.bytes, (payload.len() + 4) as u64);
        assert_eq!(write.write_calls, 2);
        assert_eq!(write.flush_calls, 1);

        let mut reader = CountingReader::new(writer.inner.as_slice());
        reader.begin_measurement();
        assert_eq!(read_msg(&mut reader).unwrap(), payload);
        let read = reader.finish_measurement();
        assert_eq!(read.wire_bytes, write.bytes);
        assert_eq!(read.read_calls, 2);
    }

    #[test]
    fn render_timing_critical_path_counts_overlapping_transfer_once() {
        let worker = WorkerRenderMetrics {
            open_us: 100_000,
            page_us: 50_000,
            render_us: 250_000,
            serialize_us: 20_000,
            write_us: 250_000,
            ..WorkerRenderMetrics::default()
        };
        let parent = ParentReadMetrics {
            read_us: 240_000,
            ..ParentReadMetrics::default()
        };
        let rtt_ms = 900.0;
        let critical_path_ms = render_critical_path_ms(worker, parent);
        assert_eq!(critical_path_ms, 670.0);
        assert!(critical_path_ms <= rtt_ms);
    }

    #[test]
    fn only_successful_instrumented_render_expects_a_metrics_frame() {
        let plain = encode_render_request(
            &resolved_test_path(Path::new("sample.pdf")),
            1,
            PdfRenderTarget::LongEdge(1024),
            Some(concat!("password-with-trailing-control-", "\u{1}")),
            false,
        );
        let measured = encode_render_request(
            &resolved_test_path(Path::new("sample.pdf")),
            1,
            PdfRenderTarget::LongEdge(1024),
            None,
            true,
        );
        assert!(!render_request_collects_metrics(&plain));
        assert!(render_request_collects_metrics(&measured));
        assert!(!worker_metrics_frame_expected(
            true,
            &[STATUS_ERR, b'e', b'r', b'r']
        ));
        assert!(!worker_metrics_frame_expected(false, &[STATUS_OK]));
        assert!(worker_metrics_frame_expected(true, &[STATUS_OK]));
    }

    #[test]
    fn analyze_page_request_and_typed_response_round_trip_without_pixels() {
        let encoded = encode_analyze_page_request(
            &resolved_test_path(Path::new("sample.pdf")),
            9,
            Some("secret"),
        );
        match decode_request(&encoded).unwrap() {
            DecodedRequest::AnalyzePage {
                path,
                page_num,
                password,
            } => {
                assert_eq!(path, PathBuf::from("sample.pdf"));
                assert_eq!(page_num, 9);
                assert_eq!(password.as_deref(), Some("secret"));
            }
            _ => panic!("unexpected decoded request"),
        }

        let mut response = vec![STATUS_OK, 1];
        response.extend_from_slice(&824u32.to_le_bytes());
        response.extend_from_slice(&1200u32.to_le_bytes());
        response.extend_from_slice(&42u32.to_le_bytes());
        assert_eq!(
            response.len(),
            14,
            "analysis response contains no raster bytes"
        );
        assert_eq!(
            PdfWorkerPool::parse_analyze_page_response(&response).unwrap(),
            PdfPageAnalysis {
                content_type: PdfPageContentType::Raster { w: 824, h: 1200 },
                page_count: 42,
            }
        );

        response[1] = 0;
        response[2..10].fill(0);
        assert_eq!(
            PdfWorkerPool::parse_analyze_page_response(&response).unwrap(),
            PdfPageAnalysis {
                content_type: PdfPageContentType::Vector,
                page_count: 42,
            }
        );
    }

    #[test]
    fn render_response_preserves_page_box_independently_from_raster_size() {
        let mut response = vec![STATUS_OK];
        response.extend_from_slice(&327u32.to_le_bytes());
        response.extend_from_slice(&473u32.to_le_bytes());
        response.push(0); // vector
        response.extend_from_slice(&0u32.to_le_bytes());
        response.extend_from_slice(&0u32.to_le_bytes());
        response.extend_from_slice(&28u32.to_le_bytes());
        response.extend_from_slice(&595.276_f32.to_le_bytes());
        response.extend_from_slice(&841.89_f32.to_le_bytes());
        response.resize(30 + 327 * 473 * 4, 0xff);

        let result = PdfWorkerPool::parse_render_response(&response).unwrap();
        assert_eq!(result.image.width(), 327);
        assert_eq!(result.image.height(), 473);
        assert_eq!(result.page_count, 28);
        assert_eq!(
            result.page_size_points.catalog_layout_dims(),
            Some((595_276, 841_890))
        );
    }

    #[test]
    fn catalog_pdf_layout_dims_reject_invalid_page_boxes() {
        assert_eq!(
            PdfPageSizePoints {
                width: f32::NAN,
                height: 842.0,
            }
            .catalog_layout_dims(),
            None
        );
        assert_eq!(
            PdfPageSizePoints {
                width: 0.0,
                height: 842.0,
            }
            .catalog_layout_dims(),
            None
        );
    }

    #[test]
    fn pdf_document_info_as_search_text_joins_fields() {
        let info = PdfDocumentInfo {
            title: Some("夕焼けの記録".to_string()),
            author: Some("Tarō Yamada".to_string()),
            subject: None,
            keywords: Some("landscape, sunset".to_string()),
        };
        let t = info.as_search_text();
        assert!(t.contains("夕焼けの記録"));
        assert!(t.contains("Tarō Yamada"));
        assert!(t.contains("landscape, sunset"));
        assert!(!t.contains("  "), "連続空白なし (空フィールドは落ちる)");
    }

    #[test]
    fn pdf_document_info_empty_gives_empty_string() {
        let info = PdfDocumentInfo::default();
        assert_eq!(info.as_search_text(), "");
    }

    #[test]
    /// 全ページ寸法の往復。**これが無いと、まだサムネイルを作っていない PDF で
    /// 見開きの単独表示も横長分割も黙って効かない** (2026-08-26 の利用者報告)。
    fn page_sizes_round_trip_and_reject_a_truncated_reply() {
        let mut encoded = vec![STATUS_OK];
        encoded.extend_from_slice(&2u32.to_le_bytes());
        for (width, height) in [(842.0f32, 595.0f32), (595.0f32, 842.0f32)] {
            encoded.extend_from_slice(&width.to_le_bytes());
            encoded.extend_from_slice(&height.to_le_bytes());
        }
        assert_eq!(
            PdfWorkerPool::parse_page_sizes_response(&encoded).unwrap(),
            vec![(842.0, 595.0), (595.0, 842.0)]
        );

        // **件数を信じて確保しない。**途中で切れた応答は失敗させる。
        assert!(PdfWorkerPool::parse_page_sizes_response(&encoded[..9]).is_err());
        let mut lying = vec![STATUS_OK];
        lying.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(PdfWorkerPool::parse_page_sizes_response(&lying).is_err());

        // 要求も往復する。opcode を足して decode 側を忘れると、ここが落ちる。
        let request =
            encode_page_sizes_request(&resolved_test_path(Path::new(r"C:ooks.pdf")), Some("pw"));
        match decode_request(&request).unwrap() {
            DecodedRequest::PageSizes { path, password } => {
                assert_eq!(path, Path::new(r"C:ooks.pdf"));
                assert_eq!(password.as_deref(), Some("pw"));
            }
            _ => panic!("MSG_PAGE_SIZES を decode 側が知らない"),
        }
    }

    #[test]
    fn anonymous_page_sizes_keep_worker_path_out_of_diagnostics_on_all_results() {
        let path = Path::new(r"C:\private\sensitive-document.pdf");
        for outcome in 0..3 {
            let calls = std::rc::Rc::new(std::cell::Cell::new(0));
            let observed_calls = calls.clone();
            let result = with_page_sizes_test_executor(
                move |request, key| {
                    observed_calls.set(observed_calls.get() + 1);
                    // The worker still receives the real source and password, while
                    // dispatcher/open/cancel diagnostics receive no path identity.
                    assert!(key.is_none());
                    assert_eq!(request.read_path.as_path(), path);
                    match decode_request(request.bytes).unwrap() {
                        DecodedRequest::PageSizes {
                            path: source,
                            password,
                        } => {
                            assert_eq!(source, path);
                            assert_eq!(password.as_deref(), Some("secret"));
                        }
                        _ => panic!("expected page sizes request"),
                    }
                    match outcome {
                        0 => {
                            let mut bytes = vec![STATUS_OK];
                            bytes.extend_from_slice(&1_u32.to_le_bytes());
                            bytes.extend_from_slice(&612_f32.to_le_bytes());
                            bytes.extend_from_slice(&792_f32.to_le_bytes());
                            Ok(bytes)
                        }
                        1 => Ok(vec![STATUS_ERR, b'x']),
                        _ => Err(std::io::ErrorKind::BrokenPipe.into()),
                    }
                },
                || get_page_sizes_anonymous(path, Some("secret")),
            );
            assert_eq!(calls.get(), 1);
            if outcome == 0 {
                assert_eq!(result.unwrap(), vec![(612.0, 792.0)]);
            } else {
                assert!(result.is_err());
            }
        }
    }

    fn with_agent_pdf_test_executor<T>(
        executor: impl for<'a> FnMut(
            PdfPoolRequest<'a>,
            Option<&Arc<AtomicBool>>,
            Option<String>,
            CancelWaitPolicy,
        ) -> std::io::Result<ProcessResponse>
        + 'static,
        run: impl FnOnce() -> T,
    ) -> T {
        struct Restore(Option<AgentPdfTestExecutor>);
        impl Drop for Restore {
            fn drop(&mut self) {
                AGENT_PDF_TEST_EXECUTOR.with(|slot| *slot.borrow_mut() = self.0.take());
            }
        }
        let _restore =
            Restore(AGENT_PDF_TEST_EXECUTOR.with(|slot| slot.replace(Some(Box::new(executor)))));
        run()
    }

    #[test]
    fn anonymous_agent_render_and_enumerate_omit_keys_and_harvest_actual_completion() {
        for render in [false, true] {
            for outcome in 0..3 {
                let path = Path::new(r"C:\private\agent-sensitive.pdf");
                let cancel = Arc::new(AtomicBool::new(false));
                let worker_cancel = cancel.clone();
                let calls = std::rc::Rc::new(std::cell::Cell::new(0));
                let observed = calls.clone();
                let result = with_agent_pdf_test_executor(
                    move |request, actual_cancel, key, policy| {
                        observed.set(observed.get() + 1);
                        assert!(key.is_none(), "agent pool must have no path-bearing key");
                        assert_eq!(policy, CancelWaitPolicy::HarvestOnCancel);
                        assert!(Arc::ptr_eq(actual_cancel.unwrap(), &worker_cancel));
                        assert_eq!(request.read_path.as_path(), path);
                        match decode_request(request.bytes).unwrap() {
                            DecodedRequest::Render {
                                path: source,
                                page_num,
                                password,
                                target,
                                collect_metrics,
                            } if render => {
                                assert_eq!(source, path);
                                assert_eq!(page_num, 3);
                                assert!(password.is_none());
                                assert_eq!(target, PdfRenderTarget::LongEdge(256));
                                assert!(!collect_metrics);
                            }
                            DecodedRequest::Enumerate {
                                path: source,
                                password,
                                options,
                            } if !render => {
                                assert_eq!(source, path);
                                assert!(password.is_none());
                                assert!(!options.want_direction);
                            }
                            _ => panic!("wrong agent PDF request"),
                        }
                        // Exercise the production wait loop itself. Cancellation
                        // after enqueue must not release this caller before the
                        // real worker's reply (success or error) is received.
                        let mut receives = 0;
                        let response = wait_for_pool_reply(
                            |_| {
                                receives += 1;
                                if receives == 1 {
                                    worker_cancel.store(true, Ordering::Release);
                                    return Err(mpsc::RecvTimeoutError::Timeout);
                                }
                                if outcome == 2 {
                                    return Ok(Err(std::io::ErrorKind::BrokenPipe.into()));
                                }
                                let bytes = if outcome == 1 {
                                    vec![STATUS_ERR, b'x']
                                } else if render {
                                    let mut bytes = vec![STATUS_OK];
                                    bytes.extend_from_slice(&1_u32.to_le_bytes()); // width
                                    bytes.extend_from_slice(&1_u32.to_le_bytes()); // height
                                    bytes.push(0); // vector
                                    bytes.extend_from_slice(&0_u32.to_le_bytes());
                                    bytes.extend_from_slice(&0_u32.to_le_bytes());
                                    bytes.extend_from_slice(&10_u32.to_le_bytes());
                                    bytes.extend_from_slice(&612_f32.to_le_bytes());
                                    bytes.extend_from_slice(&792_f32.to_le_bytes());
                                    bytes.extend_from_slice(&[0, 0, 0, 255]);
                                    bytes
                                } else {
                                    let mut bytes = vec![STATUS_OK];
                                    bytes.extend_from_slice(&0_u32.to_le_bytes());
                                    bytes
                                };
                                Ok(Ok(ProcessResponse {
                                    bytes,
                                    parent_read: ParentReadMetrics::default(),
                                    worker_render: None,
                                }))
                            },
                            actual_cancel,
                            policy,
                            key.as_deref(),
                        );
                        assert_eq!(
                            receives, 2,
                            "actual completion must be harvested after cancellation"
                        );
                        response
                    },
                    || {
                        if render {
                            render_page_anonymous(path, 3, 256, cancel.clone()).map(|_| ())
                        } else {
                            let read = resolve_read_target(path).unwrap();
                            enumerate_pages_anonymous_with_read_target(
                                path,
                                &read,
                                None,
                                Some(cancel.clone()),
                                EnumerateOptions::default(),
                            )
                            .map(|_| ())
                        }
                    },
                );
                assert_eq!(calls.get(), 1);
                assert_eq!(result.is_ok(), outcome == 0);
                assert!(cancel.load(Ordering::Acquire));
            }
        }
    }

    #[test]
    fn cancelled_anonymous_render_does_not_enqueue() {
        let result = with_agent_pdf_test_executor(
            |_, _, _, _| panic!("cancelled render must not enqueue"),
            || {
                render_page_anonymous(
                    Path::new(r"C:\private\cancelled.pdf"),
                    0,
                    256,
                    Arc::new(AtomicBool::new(true)),
                )
            },
        );
        assert_eq!(
            result.err().unwrap().kind(),
            std::io::ErrorKind::Interrupted
        );
    }

    #[test]
    fn page_sizes_preserve_existing_ui_diagnostic_identity() {
        let path = Path::new(r"C:\books\document.pdf");
        let key = crate::grid_item::pdf_file_perf_key(path);
        let sizes = with_page_sizes_test_executor(
            move |_, actual| {
                assert_eq!(actual.as_deref(), Some(key.as_str()));
                let mut bytes = vec![STATUS_OK];
                bytes.extend_from_slice(&0_u32.to_le_bytes());
                Ok(bytes)
            },
            || get_page_sizes(path, None),
        )
        .unwrap();
        assert!(sizes.is_empty());
    }

    fn with_page_sizes_test_executor<T>(
        executor: impl for<'a> FnMut(PdfPoolRequest<'a>, Option<String>) -> std::io::Result<Vec<u8>>
        + 'static,
        run: impl FnOnce() -> T,
    ) -> T {
        struct Restore(Option<PageSizesTestExecutor>);
        impl Drop for Restore {
            fn drop(&mut self) {
                PAGE_SIZES_TEST_EXECUTOR.with(|slot| *slot.borrow_mut() = self.0.take());
            }
        }
        let _restore =
            Restore(PAGE_SIZES_TEST_EXECUTOR.with(|slot| slot.replace(Some(Box::new(executor)))));
        run()
    }

    #[test]
    fn parse_get_info_response_roundtrip() {
        // IPC エンコード (ipc_get_info) とデコード (parse_get_info_response) の往復
        let mut buf = Vec::new();
        buf.push(STATUS_OK);
        for field in ["Title-abc", "", "件名", "key1 key2"] {
            let bytes = field.as_bytes();
            buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            buf.extend_from_slice(bytes);
        }
        let info = PdfWorkerPool::parse_get_info_response(&buf).unwrap();
        assert_eq!(info.title.as_deref(), Some("Title-abc"));
        assert_eq!(info.author, None, "空文字列は None にデコードされる");
        assert_eq!(info.subject.as_deref(), Some("件名"));
        assert_eq!(info.keywords.as_deref(), Some("key1 key2"));
    }

    #[test]
    fn parse_get_info_response_handles_error_status() {
        let mut buf = vec![STATUS_ERR];
        buf.extend_from_slice(b"file not found");
        let result = PdfWorkerPool::parse_get_info_response(&buf);
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.to_string().contains("file not found"));
    }

    #[test]
    fn parse_get_info_response_rejects_truncated_field() {
        // title_len = 100 だが実際のバイト数は 4 バイトだけ → エラー
        let mut buf = vec![STATUS_OK];
        buf.extend_from_slice(&100u32.to_le_bytes());
        buf.extend_from_slice(b"abcd");
        let result = PdfWorkerPool::parse_get_info_response(&buf);
        assert!(result.is_err());
    }

    #[test]
    fn worker_startup_retries_only_failed_slots() {
        let mut calls = Vec::new();
        let (_, startup) =
            attempt_worker_slots_after_prerequisite(Ok(()), 4, 3, |_, worker_id, attempt| {
                calls.push((worker_id, attempt));
                match worker_id {
                    0 | 3 => Ok(worker_id),
                    1 if attempt == 3 => Ok(worker_id),
                    _ => Err(format!("slot {worker_id} attempt {attempt}")),
                }
            })
            .unwrap();

        assert_eq!(
            calls,
            vec![
                (0, 1),
                (1, 1),
                (1, 2),
                (1, 3),
                (2, 1),
                (2, 2),
                (2, 3),
                (3, 1)
            ]
        );
        assert_eq!(
            startup
                .ready
                .iter()
                .map(|(worker_id, _)| *worker_id)
                .collect::<Vec<_>>(),
            vec![0, 1, 3]
        );
    }

    #[test]
    fn configured_pool_size_drives_worker_id_slots_and_failure_request_count() {
        let _guard = CONFIGURED_POOL_SIZE_TEST_LOCK.lock().unwrap();
        let previous = configured_pool_size();
        set_configured_pool_size(10);

        let configured = configured_pool_size();
        let queue = JobQueue::new(configured);
        let failure = PdfWorkerPoolStartupFailure::new(0, configured, "test failure".to_string());
        let slot_count = queue.in_flight_started_at.len();
        let requested_workers = failure.requested_workers;

        set_configured_pool_size(previous);

        assert_eq!(slot_count, 10);
        assert_eq!(requested_workers, 10);
    }

    /// 同じパスワードは 1 度しか確保せず、確保済みの文字列をそのまま返す。
    /// (pdfium-render の過剰な lifetime 制約を lifetime transmute なしで満たすための仕組み)
    #[test]
    fn interning_a_password_twice_reuses_the_same_allocation() {
        let first = interned_pdf_password("open-sesame");
        let second = interned_pdf_password(&String::from("open-sesame"));

        assert_eq!(first, "open-sesame");
        assert!(
            std::ptr::eq(first, second),
            "同じ文字列で確保が重複している"
        );
        assert!(!std::ptr::eq(first, interned_pdf_password("another")));
    }

    #[test]
    fn dll_failure_skips_all_worker_attempts() {
        let mut calls = 0;
        let result: Result<((), WorkerSlotStartup<()>), String> =
            attempt_worker_slots_after_prerequisite(
                Err("dll failed".to_string()),
                5,
                3,
                |_, _, _| {
                    calls += 1;
                    Ok(())
                },
            );

        assert_eq!(result.unwrap_err(), "dll failed");
        assert_eq!(calls, 0);
    }

    #[test]
    fn underfilled_startup_terminates_ready_workers_and_notifies_once() {
        #[derive(Debug)]
        struct FakeChild {
            id: usize,
            terminated: bool,
        }

        let mut workers = vec![
            FakeChild {
                id: 0,
                terminated: false,
            },
            FakeChild {
                id: 2,
                terminated: false,
            },
        ];
        let terminated = terminate_if_underfilled(&mut workers, 3, |mut child| {
            child.terminated = true;
            child
        })
        .unwrap();

        assert!(workers.is_empty());
        assert_eq!(
            terminated.iter().map(|child| child.id).collect::<Vec<_>>(),
            vec![0, 2]
        );
        assert!(terminated.iter().all(|child| child.terminated));

        let notice = PdfWorkerNotice {
            ready_workers: 2,
            requested_workers: 5,
            minimum_workers: 3,
            last_error: "readiness timed out".to_string(),
            logs_dir: PathBuf::from("logs"),
        };
        let slot = Mutex::new(None);
        publish_worker_notice_to(&slot, notice.clone());
        assert_eq!(take_worker_notice_from(&slot), Some(notice));
        assert_eq!(take_worker_notice_from(&slot), None);
    }

    #[test]
    fn pool_startup_failure_is_not_classified_as_a_password_error() {
        let message = pdf_worker_pool_unavailable_error().to_string();
        assert!(!message.contains("Password"));
        assert!(!message.to_ascii_lowercase().contains("password"));
    }

    #[test]
    fn execute_rejects_invalid_or_non_document_requests_without_enqueuing() {
        let queue = Arc::new((Mutex::new(JobQueue::new(1)), Condvar::new()));
        let pool = PdfWorkerPool {
            queue: Arc::clone(&queue),
            worker_count: 0,
            worker_ids: Vec::new(),
            dispatcher_threads: Mutex::new(Vec::new()),
            worker_children: Vec::new(),
            maintenance_wake: None,
            maintenance_thread: None,
        };

        for request in [vec![0xff], encode_shutdown_request()] {
            let error = pool
                .execute(
                    PdfPoolRequest::new(&request, &resolved_test_path(Path::new("invalid.pdf"))),
                    None,
                    JobPriority::Critical,
                    None,
                    PdfRenderValidity::Unscoped,
                    CancelWaitPolicy::AbortOnCancel,
                )
                .unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
            assert!(!error.to_string().contains("Password"));
            assert!(!error.to_string().to_ascii_lowercase().contains("password"));
        }

        let (mtx, _cv) = &*queue;
        let q = mtx.lock().unwrap();
        assert!(q.critical.is_empty());
        assert!(q.high_normal.is_empty());
        assert!(q.normal.is_empty());
        assert_eq!(q.workers_busy, 0);
        assert_eq!(q.open_in_flight, 0);
    }

    #[test]
    fn epub_manager_delete_clears_fixed_generation_for_same_run_reopen() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("book.epub");
        fs::write(&source, b"first").unwrap();
        let mut db = EpubCache::open_at(root.path()).unwrap();
        let first = publish_test_generation(&mut db, root.path(), &source);
        let first_read = resolve_epub_at(&source, root.path(), epub_pinned()).unwrap();
        assert_eq!(
            first_read.stamp,
            DocumentStamp::Generation {
                id: first.generation_id,
                pdf_size: first.pdf_size
            }
        );
        assert!(acquire_epub_delete_coverage(&source).is_err());
        drop(first_read);
        let boundary = acquire_epub_delete_coverage(&source).unwrap();
        assert!(matches!(
            db.delete_generation_now(first.generation_id).unwrap(),
            epub_cache::ImmediateDeleteOutcome::Deleted(_)
        ));
        invalidate_epub_pin_under_delete(&source, first.generation_id);
        drop(boundary);
        assert!(matches!(
            resolve_epub_at(&source, root.path(), epub_pinned()),
            Err(PdfReadError::NotConverted)
        ));
        let second = publish_test_generation(&mut db, root.path(), &source);
        assert!(second.generation_id > first.generation_id);
        assert_eq!(
            resolve_epub_at(&source, root.path(), epub_pinned())
                .unwrap()
                .stamp,
            DocumentStamp::Generation {
                id: second.generation_id,
                pdf_size: second.pdf_size
            }
        );
        with_epub_pin_guard(&source, || {
            epub_pinned()
                .lock()
                .unwrap()
                .remove(&epub_cache::src_key(&source));
        });
    }

    #[test]
    fn pinned_generation_acquisition_and_delete_start_share_one_boundary() {
        let source = PathBuf::from("C:/books/pin-delete-race.epub");
        let _pin = pin_epub_for_test(&source, 44, 100);
        let (ready_tx, ready_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let reader_source = source.clone();
        let reader = std::thread::spawn(move || {
            let target = pinned_epub_target(&reader_source).unwrap();
            ready_tx.send(target.stamp.clone()).unwrap();
            release_rx.recv().unwrap();
            drop(target);
        });
        assert_eq!(
            ready_rx.recv().unwrap(),
            DocumentStamp::Generation {
                id: 44,
                pdf_size: 100
            }
        );
        assert!(acquire_epub_delete_coverage(&source).is_err());
        release_tx.send(()).unwrap();
        reader.join().unwrap();
        let boundary = acquire_epub_delete_coverage(&source).unwrap();
        assert!(pinned_epub_target(&source).is_none());
        invalidate_epub_pin_under_delete(&source, 44);
        drop(boundary);
        assert!(pinned_epub_target(&source).is_none());
    }

    #[test]
    fn epub_generation_resolver_entries_return_only_leased_targets() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("leased-target.epub");
        fs::write(&source, b"source").unwrap();
        let mut db = EpubCache::open_at(root.path()).unwrap();
        publish_test_generation(&mut db, root.path(), &source);
        let cold = resolve_epub_at(&source, root.path(), epub_pinned()).unwrap();
        assert!(matches!(cold.0, ReadTargetKind::Generation { .. }));
        drop(cold);
        let hot = pinned_epub_target(&source).unwrap();
        assert!(matches!(hot.0, ReadTargetKind::Generation { .. }));
        drop(hot);
        let generic = resolve_read_target(&source).unwrap();
        assert!(matches!(generic.0, ReadTargetKind::Generation { .. }));
        drop(generic);
        assert!(acquire_epub_delete_coverage(&source).is_ok());
        with_epub_pin_guard(&source, || {
            epub_pinned()
                .lock()
                .unwrap()
                .remove(&epub_cache::src_key(&source));
        });
    }

    #[test]
    fn read_admitted_during_delete_resolves_after_removed_generation() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("late-reader.epub");
        fs::write(&source, b"source").unwrap();
        let mut db = EpubCache::open_at(root.path()).unwrap();
        let generation = publish_test_generation(&mut db, root.path(), &source);
        let existing = resolve_epub_at(&source, root.path(), epub_pinned()).unwrap();
        drop(existing);
        let boundary = acquire_epub_delete_coverage(&source).unwrap();
        let (started_tx, started_rx) = mpsc::channel();
        let (result_tx, result_rx) = mpsc::channel();
        let reader_source = source.clone();
        let reader_root = root.path().to_owned();
        let reader = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            result_tx
                .send(resolve_epub_at(&reader_source, &reader_root, epub_pinned()))
                .unwrap();
        });
        started_rx.recv().unwrap();
        assert!(
            result_rx
                .recv_timeout(std::time::Duration::from_millis(50))
                .is_err()
        );
        assert!(matches!(
            db.delete_generation_now(generation.generation_id).unwrap(),
            epub_cache::ImmediateDeleteOutcome::Deleted(_)
        ));
        invalidate_epub_pin_under_delete(&source, generation.generation_id);
        drop(boundary);
        assert!(matches!(
            result_rx
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap(),
            Err(PdfReadError::NotConverted)
        ));
        reader.join().unwrap();
    }

    #[test]
    fn epub_delete_refuses_prior_reader_without_waiting() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("book.epub");
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let held_source = source.clone();
        let holder = std::thread::spawn(move || {
            with_epub_pin_guard(&held_source, || {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            });
        });
        entered_rx.recv().unwrap();
        let error = acquire_epub_delete_coverage(&source)
            .err()
            .expect("busy prior reader must be refused");
        assert!(error.contains("使用中"));
        release_tx.send(()).unwrap();
        holder.join().unwrap();
        assert!(acquire_epub_delete_coverage(&source).is_ok());
    }

    #[test]
    fn unresponsive_worker_release_times_out_and_unblocks_later_operations() {
        let queue = Arc::new((Mutex::new(JobQueue::new(1)), Condvar::new()));
        let pool = PdfWorkerPool {
            queue,
            worker_count: 1,
            worker_ids: vec![0],
            dispatcher_threads: Mutex::new(Vec::new()),
            worker_children: Vec::new(),
            maintenance_wake: None,
            maintenance_thread: None,
        };
        let path = PathBuf::from("unresponsive-worker-book.g1.pdf");
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(30);
        let error = release_epub_document_for_delete_with_pool(&path, deadline, Some(&pool))
            .err()
            .expect("unresponsive worker must fail");
        assert!(error.contains("終了せず"));
        // The timed-out operation must not leave the admission boundary held.
        let later = release_epub_document_for_delete_with_pool(
            &path,
            std::time::Instant::now() + std::time::Duration::from_secs(1),
            None,
        );
        assert!(later.is_ok());
    }

    #[test]
    fn release_document_request_round_trips_its_target_path() {
        let path = resolved_test_path(Path::new("book.g1.pdf"));
        let encoded = encode_release_document_request(&path);
        assert!(matches!(
            decode_request(&encoded).unwrap(),
            DecodedRequest::ReleaseDocument { path: decoded } if decoded == path.as_path()
        ));
    }

    fn fence_858b_test_pool(worker_count: usize) -> PdfWorkerPool {
        PdfWorkerPool {
            queue: Arc::new((Mutex::new(JobQueue::new(worker_count)), Condvar::new())),
            worker_count,
            worker_ids: (0..worker_count).collect(),
            dispatcher_threads: Mutex::new(Vec::new()),
            worker_children: Vec::new(),
            maintenance_wake: None,
            maintenance_thread: None,
        }
    }

    #[test]
    fn fence_858b_releases_only_covered_workers_with_original_read_path() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("held");
        let original = PathBuf::from(format!(r"\\?\{}", folder.join("Book.pdf").display()));
        let held = PdfDocumentIdentity {
            path: resolved_test_path(&original),
            password: Some("secret".into()),
        };
        let pool = fence_858b_test_pool(4);
        let guard = crate::mutation_fence::begin_with_releases(&[folder.clone()], || {});
        let mut q = pool.queue.0.lock().unwrap();
        q.worker_documents[0] = Some(held.clone());
        q.worker_documents[1] = Some(PdfDocumentIdentity {
            path: resolved_test_path(&root.path().join("held-other").join("book.pdf")),
            password: None,
        });
        q.worker_documents[2] = Some(PdfDocumentIdentity {
            path: resolved_test_path(&folder),
            password: None,
        });

        let replies = queue_fenced_document_releases(&mut q, &pool.worker_ids);

        assert_eq!(replies.len(), 1);
        assert_eq!(q.release_slots[0].len(), 1);
        let release = q.release_slots[0].pop_front().unwrap();
        assert_eq!(release.path, held.path);
        assert!(matches!(
            decode_request(&encode_release_document_request(&release.path)).unwrap(),
            DecodedRequest::ReleaseDocument { path } if path == original
        ));
        assert!(q.release_slots[1..].iter().all(|slot| slot.is_empty()));
        assert_eq!(q.worker_documents[0].as_ref(), Some(&held));
        release.reply.send(Ok(())).unwrap();
        replies[0].recv().unwrap().unwrap();
        drop(q);
        drop(guard);
    }

    #[test]
    fn fence_858b_open_response_queues_release_before_job_completion() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("opening");
        let identity = PdfDocumentIdentity {
            path: resolved_test_path(&folder.join("book.pdf")),
            password: None,
        };
        let _guard = crate::mutation_fence::begin_with_releases(&[folder], || {});
        let mut q = JobQueue::new(3);
        q.workers_busy = 1;

        record_worker_open_result(&mut q, 0, &identity, true);
        record_worker_open_result(&mut q, 1, &identity, false);
        let outside = PdfDocumentIdentity {
            path: resolved_test_path(&root.path().join("outside.pdf")),
            password: None,
        };
        record_worker_open_result(&mut q, 2, &outside, true);

        assert_eq!(q.workers_busy, 1);
        assert_eq!(q.worker_documents[0].as_ref(), Some(&identity));
        assert_eq!(q.release_slots[0].len(), 1);
        assert_eq!(q.release_slots[0][0].path, identity.path);
        assert!(q.worker_documents[1].is_none());
        assert!(q.release_slots[1..].iter().all(|slot| slot.is_empty()));
    }

    #[test]
    fn fence_858b_epub_and_fence_releases_keep_fifo_and_both_acknowledge() {
        for fence_first in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let folder = root.path().join("covered");
            let held_path = folder.join("held.pdf");
            let epub_path = folder.join("book.g1.pdf");
            let _guard = crate::mutation_fence::begin_with_releases(&[folder], || {});
            let pool = Arc::new(fence_858b_test_pool(1));
            pool.queue.0.lock().unwrap().worker_documents[0] = Some(PdfDocumentIdentity {
                path: resolved_test_path(&held_path),
                password: None,
            });
            let fence_replies = if fence_first {
                queue_fenced_document_releases(&mut pool.queue.0.lock().unwrap(), &[0])
            } else {
                Vec::new()
            };
            let deleting_pool = Arc::clone(&pool);
            let deleting_path = epub_path.clone();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let deleting = std::thread::spawn(move || {
                release_epub_document_for_delete_with_pool(
                    &deleting_path,
                    deadline,
                    Some(&deleting_pool),
                )
            });
            let mut q = pool.queue.0.lock().unwrap();
            let expected = if fence_first { 2 } else { 1 };
            while q.release_slots[0].len() < expected {
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                assert!(!remaining.is_zero(), "EPUB release did not enqueue");
                q = pool.queue.1.wait_timeout(q, remaining).unwrap().0;
            }
            let fence_replies = if fence_first {
                fence_replies
            } else {
                queue_fenced_document_releases(&mut q, &[0])
            };
            let expected_paths = if fence_first {
                [held_path, epub_path]
            } else {
                [epub_path, held_path]
            };
            for expected_path in expected_paths {
                let Some(DispatcherWork::Release(release)) = try_pop_dispatch_work(&mut q, 0, 1)
                else {
                    panic!("both releases must precede document jobs");
                };
                assert_eq!(release.path.as_path(), expected_path);
                release.reply.send(Ok(())).unwrap();
            }
            assert!(q.release_slots[0].is_empty());
            drop(q);
            fence_replies[0].recv().unwrap().unwrap();
            drop(deleting.join().unwrap().unwrap());
        }
    }

    #[test]
    fn fence_858b_ack_follows_inflight_job_and_precedes_next_document() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("inflight");
        let _guard = crate::mutation_fence::begin_with_releases(&[folder.clone()], || {});
        let mut fake = TestPdfQueue::new();
        let first_reply = fake.enqueue("first", PdfRenderValidity::Unscoped, JobPriority::Critical);
        let dispatch = {
            let mut q = fake.queue.0.lock().unwrap();
            q.critical.front_mut().unwrap().document_identity = PdfDocumentIdentity {
                path: resolved_test_path(&folder.join("book.pdf")),
                password: None,
            };
            let Some(DispatcherWork::Document(dispatch)) =
                try_pop_dispatch_work(&mut q, 0, DEFAULT_POOL_SIZE)
            else {
                panic!("first document must dispatch");
            };
            record_worker_open_result(&mut q, 0, &dispatch.job.document_identity, true);
            dispatch
        };
        let mut replies = {
            let mut q = fake.queue.0.lock().unwrap();
            assert_eq!(q.workers_busy, 1);
            queue_fenced_document_releases(&mut q, &[0])
        };
        let fence_reply = replies.pop().unwrap();
        let next_reply = fake.enqueue("next", PdfRenderValidity::Unscoped, JobPriority::Critical);
        assert!(matches!(
            fence_reply.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        assert!(matches!(
            first_reply.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        fake.complete_dispatch(dispatch);
        first_reply.recv().unwrap();
        assert!(matches!(
            fence_reply.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        let mut q = fake.queue.0.lock().unwrap();
        assert_eq!(q.workers_busy, 0);
        // The OPEN release has no waiter; the fence release follows it.
        for _ in 0..2 {
            let Some(DispatcherWork::Release(release)) =
                try_pop_dispatch_work(&mut q, 0, DEFAULT_POOL_SIZE)
            else {
                panic!("release must precede the next document");
            };
            let _ = release.reply.send(Ok(()));
        }
        fence_reply.recv().unwrap().unwrap();
        assert!(matches!(
            next_reply.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        assert!(matches!(
            try_pop_dispatch_work(&mut q, 0, DEFAULT_POOL_SIZE),
            Some(DispatcherWork::Document(_))
        ));
    }

    #[test]
    fn fence_858b_uninitialized_pool_does_not_start_workers() {
        release_fenced_documents_with_pool(None, std::time::Instant::now());
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "requires a prepared disposable portable-smoke worker"]
    fn fence_858b_real_child_document_blocks_parent_move_until_release() {
        let exe =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("target/portable-smoke/mimageviewer.exe");
        assert!(
            exe.is_file(),
            "prepare the disposable portable-smoke copy first"
        );
        let root = tempfile::tempdir().unwrap();
        let data_dir = root.path().join("data");
        fs::create_dir(&data_dir).unwrap();
        let parent = root.path().join("parent");
        let destination = root.path().join("destination");
        let moved = destination.join("parent");
        fs::create_dir(&parent).unwrap();
        fs::create_dir(&destination).unwrap();
        let path = parent.join("book.pdf");
        fs::write(&path, minimal_direction_pdf(None)).unwrap();

        let (child, io) = spawn_worker_process(&exe, &data_dir, 0).unwrap();
        let pid = child.id();
        let child_slot = Arc::new(Mutex::new(Some(child)));
        let mut pool = fence_858b_test_pool(1);
        pool.worker_children.push(Arc::clone(&child_slot));
        let queue = Arc::clone(&pool.queue);
        let dispatcher = std::thread::spawn(move || run_dispatcher(0, 1, queue, child_slot, io));
        pool.dispatcher_threads.lock().unwrap().push(dispatcher);
        let read_path = resolved_test_path(&path);
        let request = encode_enumerate_request(&read_path, None, EnumerateOptions::default());
        let response = pool
            .execute(
                PdfPoolRequest::new(&request, &read_path),
                None,
                JobPriority::Critical,
                None,
                PdfRenderValidity::Unscoped,
                CancelWaitPolicy::AbortOnCancel,
            )
            .unwrap();
        assert_eq!(
            PdfWorkerPool::parse_enumerate_response(&response.bytes)
                .unwrap()
                .pages
                .len(),
            1
        );
        let blocked = crate::shell_file_ops::fence_858b_transfer_for_probe(
            parent.clone(),
            destination.clone(),
            true,
        )
        .unwrap();
        eprintln!("858b child probe: pid={pid} retained parent move: {blocked:?}");
        assert_eq!(
            blocked.classification(),
            crate::shell_file_ops::ShellOperationClassification::Interrupted
        );
        assert_eq!(blocked.abort_query, Ok(true));
        assert!(parent.join("book.pdf").is_file());
        assert!(!moved.exists());

        let _guard = crate::mutation_fence::begin_with_releases(&[parent.clone()], || {
            release_fenced_documents_with_pool(
                Some(&pool),
                std::time::Instant::now() + std::time::Duration::from_secs(5),
            );
        });
        assert!(pool.queue.0.lock().unwrap().worker_documents[0].is_none());
        let released = crate::shell_file_ops::fence_858b_transfer_for_probe(
            parent.clone(),
            destination,
            false,
        )
        .unwrap();
        eprintln!("858b child probe: pid={pid} released parent move: {released:?}");
        assert_eq!(
            released.classification(),
            crate::shell_file_ops::ShellOperationClassification::Completed
        );
        assert_eq!(released.abort_query, Ok(false));
        assert!(!parent.exists());
        assert!(moved.join("book.pdf").is_file());
    }

    // ── Context epoch tests (PdfWorkerPool 内部ロジックのみ、PDFium IPC は使わない) ──

    /// JobQueue を直接構築して drain_stale_jobs と pop ロジックを検証する。
    /// 実プールを起動せず、Mutex<JobQueue> を直接操作する。
    fn make_test_job(
        priority: JobPriority,
        validity: PdfRenderValidity,
    ) -> (Job, mpsc::Receiver<std::io::Result<ProcessResponse>>) {
        let (tx, rx) = mpsc::channel();
        let job = Job {
            request: vec![],
            document_identity: test_document_identity("test.pdf", None),
            cancel: None,
            reply: tx,
            priority,
            enqueued_at: std::time::Instant::now(),
            perf_key: None,
            validity,
        };
        (job, rx)
    }

    fn make_test_job_for_document(
        priority: JobPriority,
        validity: PdfRenderValidity,
        identity: PdfDocumentIdentity,
    ) -> (Job, mpsc::Receiver<std::io::Result<ProcessResponse>>) {
        let (mut job, rx) = make_test_job(priority, validity);
        job.document_identity = identity;
        (job, rx)
    }

    fn empty_queue() -> Arc<(Mutex<JobQueue>, Condvar)> {
        Arc::new((Mutex::new(JobQueue::new(DEFAULT_POOL_SIZE)), Condvar::new()))
    }

    #[test]
    fn viewer_prune_is_owner_local_in_both_directions_and_replies_once() {
        for invalidate_a in [true, false] {
            let mut a = PdfRenderEpochOwner::fresh();
            let mut b = PdfRenderEpochOwner::fresh();
            let fake = TestPdfQueue::new();
            let target = PdfRenderValidity::Viewer(a.snapshot());
            let sibling = PdfRenderValidity::Viewer(b.snapshot());
            let replies: Vec<_> = [JobPriority::HighNormal, JobPriority::Normal]
                .into_iter()
                .flat_map(|priority| {
                    [target.clone(), sibling.clone()]
                        .into_iter()
                        .map(move |validity| (priority, validity))
                })
                .map(|(priority, validity)| fake.enqueue("same.pdf#0", validity, priority))
                .collect();
            let unscoped = fake.enqueue(
                "same.pdf#0",
                PdfRenderValidity::Unscoped,
                JobPriority::Normal,
            );
            let critical = fake.enqueue("same.pdf#0", target.clone(), JobPriority::Critical);
            if invalidate_a {
                a.advance();
            } else {
                b.advance();
            }
            fake.prune_stale();
            fake.prune_stale();
            for (index, reply) in replies.iter().enumerate() {
                if (index % 2 == 0) == invalidate_a {
                    assert_eq!(
                        reply.recv().unwrap_err().kind(),
                        std::io::ErrorKind::Interrupted
                    );
                    assert!(matches!(
                        reply.try_recv(),
                        Err(mpsc::TryRecvError::Disconnected)
                    ));
                } else {
                    assert!(matches!(reply.try_recv(), Err(mpsc::TryRecvError::Empty)));
                }
            }
            assert!(matches!(
                unscoped.try_recv(),
                Err(mpsc::TryRecvError::Empty)
            ));
            assert!(matches!(
                critical.try_recv(),
                Err(mpsc::TryRecvError::Empty)
            ));
            let q = fake.queue.0.lock().unwrap();
            assert_eq!(q.high_normal.len(), 1);
            assert_eq!(q.normal.len(), 2);
            assert_eq!(q.critical.len(), 1);
            assert_eq!(
                (q.normal_in_flight, q.workers_busy, q.open_in_flight),
                (0, 0, 0)
            );
            let expected = if invalidate_a { &sibling } else { &target };
            assert!(q.high_normal[0].validity.same_request(expected));
            assert!(q.normal[0].validity.same_request(expected));
        }
    }

    #[test]
    fn late_enqueue_after_sweep_and_retire_is_interrupted_without_ipc() {
        let mut a = PdfRenderEpochOwner::fresh();
        let b = PdfRenderEpochOwner::fresh();
        let old = PdfRenderValidity::Viewer(a.snapshot());
        let mut fake = TestPdfQueue::new();
        a.advance();
        fake.prune_stale();
        let late = fake.enqueue("same.pdf#0", old, JobPriority::Normal);
        assert!(fake.complete_next());
        assert_eq!(
            late.recv().unwrap_err().kind(),
            std::io::ErrorKind::Interrupted
        );
        assert_eq!(fake.ipc_calls, 0);
        assert!(matches!(
            late.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
        let fresh = fake.enqueue(
            "same.pdf#0",
            PdfRenderValidity::Viewer(a.snapshot()),
            JobPriority::Normal,
        );
        let sibling = fake.enqueue(
            "same.pdf#0",
            PdfRenderValidity::Viewer(b.snapshot()),
            JobPriority::Normal,
        );
        assert!(fake.complete_next());
        assert!(fake.complete_next());
        fresh.recv().unwrap();
        sibling.recv().unwrap();
        assert_eq!(fake.ipc_calls, 2);
        let retired = PdfRenderValidity::Viewer(a.snapshot());
        a.retire();
        let late = fake.enqueue("same.pdf#0", retired, JobPriority::Normal);
        assert!(fake.complete_next());
        assert_eq!(
            late.recv().unwrap_err().kind(),
            std::io::ErrorKind::Interrupted
        );
        let q = fake.queue.0.lock().unwrap();
        assert_eq!(
            (q.normal_in_flight, q.workers_busy, q.open_in_flight),
            (0, 0, 0)
        );
    }

    #[test]
    fn accepted_in_flight_reply_survives_owner_advance_and_sibling_completes() {
        let mut a = PdfRenderEpochOwner::fresh();
        let b = PdfRenderEpochOwner::fresh();
        let old_a = PdfRenderValidity::Viewer(a.snapshot());
        let current_b = PdfRenderValidity::Viewer(b.snapshot());
        let a_cancel = Arc::new(AtomicBool::new(false));
        let mut fake = TestPdfQueue::new();
        let a_reply = fake.enqueue("same.pdf#0", old_a.clone(), JobPriority::Normal);
        let b_reply = fake.enqueue("same.pdf#0", current_b.clone(), JobPriority::Normal);
        let dispatch = {
            let mut q = fake.queue.0.lock().unwrap();
            let request = encode_render_request(
                &q.normal[0].document_identity.path,
                0,
                PdfRenderTarget::LongEdge(256),
                None,
                false,
            );
            q.normal[0].request = request.clone();
            q.normal[1].request = request;
            q.normal[0].cancel = Some(Arc::clone(&a_cancel));
            assert_eq!(q.normal[0].document_identity, q.normal[1].document_identity);
            assert_eq!(q.normal[0].request, q.normal[1].request);
            let dispatch = try_pop_dispatch_job(
                &mut q,
                0,
                non_critical_lane_caps(DEFAULT_POOL_SIZE, true),
                open_admission_caps(),
            )
            .unwrap();
            // This is the actual pre-IPC checkpoint. Everything after it models
            // the already accepted IPC branch, which never rechecks the ticket.
            assert!(!queued_job_is_interrupted(&dispatch.job));
            dispatch
        };
        let (started, started_rx) = mpsc::channel();
        let (resume, resume_rx) = mpsc::channel();
        let queue = Arc::clone(&fake.queue);
        let worker = std::thread::spawn(move || {
            started.send(()).unwrap();
            resume_rx.recv().unwrap();
            let response = ProcessResponse {
                bytes: vec![STATUS_OK],
                parent_read: ParentReadMetrics::default(),
                worker_render: None,
            };
            let _ = dispatch.job.reply.send(Ok(response));
            let mut q = queue.0.lock().unwrap();
            if dispatch.needs_open {
                q.open_in_flight -= 1;
            }
            finish_dispatch_counts(&mut q, 0, true);
            queue.1.notify_all();
        });
        started_rx.recv().unwrap();
        a.advance();
        fake.prune_stale();
        assert!(old_a.is_stale());
        assert!(current_b.is_current());
        // Owner publication is separate from cancel. Existing Abort/Harvest wait
        // policies therefore retain their respective contracts for started IPC.
        assert!(!a_cancel.load(Ordering::Relaxed));
        assert!(matches!(a_reply.try_recv(), Err(mpsc::TryRecvError::Empty)));
        assert!(matches!(b_reply.try_recv(), Err(mpsc::TryRecvError::Empty)));
        assert!(fake.complete_next());
        b_reply.recv().unwrap();
        assert!(matches!(
            b_reply.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
        assert_eq!(fake.ipc_calls, 1);
        resume.send(()).unwrap();
        a_reply.recv().unwrap();
        worker.join().unwrap();
        assert!(matches!(
            a_reply.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
        let q = fake.queue.0.lock().unwrap();
        assert_eq!(
            (q.normal_in_flight, q.workers_busy, q.open_in_flight),
            (0, 0, 0)
        );
        // Source cache identity is independent of either viewer's ticket. A's
        // advance cannot turn the identical source into a cache miss for B.
        let cache_a = document_cache_key("same.pdf", None, 10, 100);
        let cache_b = document_cache_key("same.pdf", None, 10, 100);
        assert!(cache_a == cache_b);
        assert!(should_reuse_pdf_document(Some(&cache_a), Some(&cache_b)));
    }

    #[test]
    fn popped_job_has_exclusive_terminal_and_releases_counts_once() {
        let mut owner = PdfRenderEpochOwner::fresh();
        let mut fake = TestPdfQueue::new();
        let reply = fake.enqueue(
            "same.pdf#0",
            PdfRenderValidity::Viewer(owner.snapshot()),
            JobPriority::HighNormal,
        );
        let dispatch = {
            let mut q = fake.queue.0.lock().unwrap();
            let dispatch = try_pop_dispatch_job(
                &mut q,
                0,
                non_critical_lane_caps(DEFAULT_POOL_SIZE, true),
                open_admission_caps(),
            )
            .unwrap();
            assert_eq!(
                (q.normal_in_flight, q.workers_busy, q.open_in_flight),
                (1, 1, 1)
            );
            dispatch
        };
        owner.advance();
        fake.prune_stale();
        assert!(matches!(reply.try_recv(), Err(mpsc::TryRecvError::Empty)));
        fake.complete_dispatch(dispatch);
        assert_eq!(
            reply.recv().unwrap_err().kind(),
            std::io::ErrorKind::Interrupted
        );
        assert!(matches!(
            reply.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
        assert_eq!(fake.ipc_calls, 0);
        let q = fake.queue.0.lock().unwrap();
        assert_eq!(
            (q.normal_in_flight, q.workers_busy, q.open_in_flight),
            (0, 0, 0)
        );
    }

    #[test]
    fn promotion_waits_for_target_late_arrival_and_new_generation() {
        let mut a = PdfRenderEpochOwner::fresh();
        let b = PdfRenderEpochOwner::fresh();
        let old = PdfRenderValidity::Viewer(a.snapshot());
        a.advance();
        let target = PdfRenderValidity::Viewer(a.snapshot());
        let sibling = PdfRenderValidity::Viewer(b.snapshot());
        let fake = TestPdfQueue::new();
        let keys = HashSet::from(["same.pdf#0".to_owned()]);
        let _b_normal = fake.enqueue("same.pdf#0", sibling.clone(), JobPriority::Normal);
        let _b_high = fake.enqueue("same.pdf#0", sibling.clone(), JobPriority::HighNormal);
        let _old = fake.enqueue("same.pdf#0", old, JobPriority::Normal);
        let _unscoped = fake.enqueue(
            "same.pdf#0",
            PdfRenderValidity::Unscoped,
            JobPriority::Normal,
        );
        let _critical = fake.enqueue("same.pdf#0", target.clone(), JobPriority::Critical);
        let missing = promote_queued_jobs(&fake.queue, &keys, &target, PromoteScope::GridVisible);
        assert_eq!(
            (
                missing.promoted,
                missing.already_high,
                missing.not_found_keys
            ),
            (0, 0, 1)
        );
        {
            let q = fake.queue.0.lock().unwrap();
            assert!(q.high_normal[0].validity.same_request(&sibling));
            assert_eq!(q.normal[0].priority, JobPriority::Normal);
            assert!(q.normal[0].validity.same_request(&sibling));
        }
        let _late = fake.enqueue("same.pdf#0", target.clone(), JobPriority::Normal);
        let found = promote_queued_jobs(&fake.queue, &keys, &target, PromoteScope::GridVisible);
        assert_eq!(
            (found.promoted, found.already_high, found.not_found_keys),
            (1, 0, 0)
        );
        {
            let q = fake.queue.0.lock().unwrap();
            assert!(q.high_normal[0].validity.same_request(&target));
            assert!(q.high_normal[1].validity.same_request(&sibling));
            assert_eq!(q.normal[0].priority, JobPriority::Normal);
        }
        a.advance();
        let next = PdfRenderValidity::Viewer(a.snapshot());
        let missing = promote_queued_jobs(&fake.queue, &keys, &next, PromoteScope::GridVisible);
        assert_eq!(
            (
                missing.promoted,
                missing.already_high,
                missing.not_found_keys
            ),
            (0, 0, 1)
        );
        let _late = fake.enqueue("same.pdf#0", next.clone(), JobPriority::Normal);
        assert_eq!(
            promote_queued_jobs(&fake.queue, &keys, &next, PromoteScope::GridVisible).promoted,
            1
        );
        // A stale target cannot promote or claim found even when queued old A exists.
        let stale = promote_queued_jobs(&fake.queue, &keys, &target, PromoteScope::GridVisible);
        assert_eq!(
            (stale.promoted, stale.already_high, stale.not_found_keys),
            (0, 0, 1)
        );
    }

    #[test]
    fn fullscreen_promotion_only_matches_explicit_unscoped_work() {
        let a = PdfRenderEpochOwner::fresh();
        let viewer = PdfRenderValidity::Viewer(a.snapshot());
        let fake = TestPdfQueue::new();
        let keys = HashSet::from(["same.pdf#0".to_owned()]);
        let _viewer = fake.enqueue("same.pdf#0", viewer.clone(), JobPriority::Normal);
        let missing = promote_queued_jobs(
            &fake.queue,
            &keys,
            &PdfRenderValidity::Unscoped,
            PromoteScope::FullscreenCurrent,
        );
        assert_eq!(
            (
                missing.promoted,
                missing.already_high,
                missing.not_found_keys
            ),
            (0, 0, 1)
        );
        for priority in [
            JobPriority::Normal,
            JobPriority::HighNormal,
            JobPriority::Critical,
        ] {
            let _reply = fake.enqueue("same.pdf#0", PdfRenderValidity::Unscoped, priority);
        }
        let found = promote_queued_jobs(
            &fake.queue,
            &keys,
            &PdfRenderValidity::Unscoped,
            PromoteScope::FullscreenCurrent,
        );
        assert_eq!(
            (found.promoted, found.already_high, found.not_found_keys),
            (1, 2, 0)
        );
        let invalid =
            promote_queued_jobs(&fake.queue, &keys, &viewer, PromoteScope::FullscreenCurrent);
        assert_eq!(
            (
                invalid.promoted,
                invalid.already_high,
                invalid.not_found_keys
            ),
            (0, 0, 1)
        );
        let q = fake.queue.0.lock().unwrap();
        assert_eq!(q.critical[0].priority, JobPriority::Critical);
        assert_eq!(q.normal[0].priority, JobPriority::Normal);
        assert!(q.normal[0].validity.same_request(&viewer));
    }

    #[test]
    fn maintenance_wake_coalesces_and_worker_disconnect_terminates() {
        let mut a = PdfRenderEpochOwner::fresh();
        let mut b = PdfRenderEpochOwner::fresh();
        let fake = TestPdfQueue::new();
        let a_reply = fake.enqueue(
            "same.pdf#0",
            PdfRenderValidity::Viewer(a.snapshot()),
            JobPriority::Normal,
        );
        let b_reply = fake.enqueue(
            "same.pdf#0",
            PdfRenderValidity::Viewer(b.snapshot()),
            JobPriority::HighNormal,
        );
        let (wake, rx) = mpsc::sync_channel(1);
        a.advance();
        wake.try_send(()).unwrap();
        b.retire();
        assert!(matches!(
            wake.try_send(()),
            Err(mpsc::TrySendError::Full(()))
        ));
        let queue = Arc::clone(&fake.queue);
        let worker = std::thread::spawn(move || run_epoch_maintenance(queue, rx));
        a_reply.recv().unwrap_err();
        b_reply.recv().unwrap_err();
        // Worker returned to blocking recv; this new wake observes latest state.
        let new_a = fake.enqueue(
            "same.pdf#0",
            PdfRenderValidity::Viewer(a.snapshot()),
            JobPriority::Normal,
        );
        a.advance();
        wake.try_send(()).unwrap();
        assert_eq!(
            new_a.recv().unwrap_err().kind(),
            std::io::ErrorKind::Interrupted
        );
        drop(wake);
        worker.join().unwrap();
    }

    #[test]
    fn advance_during_maintenance_keeps_a_followup_wake() {
        let mut a = PdfRenderEpochOwner::fresh();
        let mut b = PdfRenderEpochOwner::fresh();
        let fake = TestPdfQueue::new();
        let a_reply = fake.enqueue(
            "same.pdf#0",
            PdfRenderValidity::Viewer(a.snapshot()),
            JobPriority::Normal,
        );
        let b_reply = fake.enqueue(
            "same.pdf#0",
            PdfRenderValidity::Viewer(b.snapshot()),
            JobPriority::HighNormal,
        );
        let (wake, rx) = mpsc::sync_channel(1);
        let (entered, entered_rx) = mpsc::channel();
        let (resume, resume_rx) = mpsc::channel();
        let queue = Arc::clone(&fake.queue);
        let mut sweep = 0;
        let worker = std::thread::spawn(move || {
            run_epoch_maintenance_observed(queue, rx, || {
                sweep += 1;
                entered.send(sweep).unwrap();
                if sweep == 1 {
                    resume_rx.recv().unwrap();
                }
            })
        });
        a.advance();
        wake.try_send(()).unwrap();
        assert_eq!(entered_rx.recv().unwrap(), 1);
        // First wake is consumed, while its maintenance pass is still in progress.
        b.advance();
        wake.try_send(()).unwrap();
        b.retire();
        assert!(matches!(
            wake.try_send(()),
            Err(mpsc::TrySendError::Full(()))
        ));
        resume.send(()).unwrap();
        assert_eq!(
            a_reply.recv().unwrap_err().kind(),
            std::io::ErrorKind::Interrupted
        );
        assert_eq!(
            b_reply.recv().unwrap_err().kind(),
            std::io::ErrorKind::Interrupted
        );
        assert_eq!(entered_rx.recv().unwrap(), 2);
        assert!(matches!(
            a_reply.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
        assert!(matches!(
            b_reply.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
        drop(wake);
        worker.join().unwrap();
    }

    #[test]
    fn ten_thousand_jobs_publication_does_not_need_the_queue_mutex() {
        let mut a = PdfRenderEpochOwner::fresh();
        let b = PdfRenderEpochOwner::fresh();
        let fake = TestPdfQueue::new();
        let (wake, wake_rx) = mpsc::sync_channel(1);
        let (started, started_rx) = mpsc::channel();
        let (entered, entered_rx) = mpsc::channel();
        let sweeps = Arc::new(AtomicUsize::new(0));
        let worker_sweeps = Arc::clone(&sweeps);
        let queue = Arc::clone(&fake.queue);
        let worker = std::thread::spawn(move || {
            started.send(std::time::Instant::now()).unwrap();
            run_epoch_maintenance_observed(queue, wake_rx, || {
                worker_sweeps.fetch_add(1, Ordering::Relaxed);
                entered.send(std::time::Instant::now()).unwrap();
            });
        });
        let worker_started = started_rx.recv().unwrap();
        let mut replies = Vec::new();
        let mut sibling_replies = Vec::new();
        for _ in 0..5_000 {
            replies.push(fake.enqueue(
                "same.pdf#0",
                PdfRenderValidity::Viewer(a.snapshot()),
                JobPriority::Normal,
            ));
            sibling_replies.push(fake.enqueue(
                "same.pdf#0",
                PdfRenderValidity::Viewer(b.snapshot()),
                JobPriority::Normal,
            ));
        }
        assert_eq!(
            sweeps.load(Ordering::Relaxed),
            0,
            "maintenance stays in recv without a wake"
        );
        // The worker consumes its wake before queue lock acquisition. Publication
        // while that lock is held completes without an ACK or any queue scan.
        let (publication, coalesced_publication, idle_exposure, contention_exposure, released) = {
            let q = fake.queue.0.lock().unwrap();
            let publish_started = std::time::Instant::now();
            a.advance();
            try_wake_epoch_maintenance(&wake);
            let publication = publish_started.elapsed();
            let worker_entered = entered_rx.recv().unwrap();
            assert_eq!(q.normal.len(), 10_000);
            let publish_started = std::time::Instant::now();
            a.advance();
            try_wake_epoch_maintenance(&wake);
            a.retire();
            try_wake_epoch_maintenance(&wake);
            let coalesced_publication = publish_started.elapsed();
            assert!(matches!(
                wake.try_send(()),
                Err(mpsc::TrySendError::Full(()))
            ));
            assert_eq!(
                q.normal.len(),
                10_000,
                "UI publication did not scan or free queued jobs"
            );
            let released = std::time::Instant::now();
            let idle_exposure = worker_entered.duration_since(worker_started);
            let contention_exposure = released.duration_since(worker_entered);
            drop(q);
            (
                publication,
                coalesced_publication,
                idle_exposure,
                contention_exposure,
                released,
            )
        };
        for reply in replies {
            assert_eq!(
                reply.recv().unwrap_err().kind(),
                std::io::ErrorKind::Interrupted
            );
        }
        let completion = released.elapsed();
        entered_rx.recv().unwrap(); // Follow-up wake remains observable during contention.
        assert_eq!(fake.queue.0.lock().unwrap().normal.len(), 5_000);
        for reply in sibling_replies {
            assert!(matches!(reply.try_recv(), Err(mpsc::TryRecvError::Empty)));
        }
        assert!(b.snapshot().is_current());
        drop(wake);
        worker.join().unwrap();
        eprintln!(
            "pdf_epoch_fake_10k: publication_ns={} coalesced_publication_ns={} idle_recv_exposure_us={} held_queue_exposure_us={} release_to_5000_replies_us={} sweeps={}; synthetic wall times, no hardware performance acceptance",
            publication.as_nanos(),
            coalesced_publication.as_nanos(),
            idle_exposure.as_micros(),
            contention_exposure.as_micros(),
            completion.as_micros(),
            sweeps.load(Ordering::Relaxed),
        );
    }

    #[test]
    fn ten_thousand_jobs_reports_separate_prune_and_reply_costs() {
        let mut owner = PdfRenderEpochOwner::fresh();
        let fake = TestPdfQueue::new();
        let replies: Vec<_> = (0..10_000)
            .map(|_| {
                fake.enqueue(
                    "same.pdf#0",
                    PdfRenderValidity::Viewer(owner.snapshot()),
                    JobPriority::Normal,
                )
            })
            .collect();
        let publish_started = std::time::Instant::now();
        owner.advance();
        let publication = publish_started.elapsed();
        let prune_started = std::time::Instant::now();
        let drained = drain_stale_jobs(&fake.queue);
        let prune = prune_started.elapsed();
        assert_eq!(drained.len(), 10_000);
        let reply_started = std::time::Instant::now();
        reply_stale_jobs(drained);
        let reply_and_free = reply_started.elapsed();
        for reply in replies {
            assert_eq!(
                reply.recv().unwrap_err().kind(),
                std::io::ErrorKind::Interrupted
            );
        }
        let q = fake.queue.0.lock().unwrap();
        assert!(q.normal.is_empty());
        assert_eq!(
            (q.normal_in_flight, q.workers_busy, q.open_in_flight),
            (0, 0, 0)
        );
        eprintln!(
            "pdf_epoch_fake_10k_phases: publication_ns={} prune_10000_us={} reply_and_free_10000_us={}; synthetic wall times, no time assertions",
            publication.as_nanos(),
            prune.as_micros(),
            reply_and_free.as_micros(),
        );
    }

    #[test]
    fn open_admission_rules_are_table_driven() {
        let caps = open_admission_caps();
        assert_eq!(
            caps,
            OpenAdmissionCaps {
                total: 3,
                non_critical: 2,
            }
        );
        let cases = [
            (JobPriority::Critical, false, 3, false, OpenAdmission::Admit),
            (JobPriority::Critical, false, 3, true, OpenAdmission::Admit),
            (
                JobPriority::HighNormal,
                false,
                3,
                false,
                OpenAdmission::Admit,
            ),
            (
                JobPriority::HighNormal,
                false,
                3,
                true,
                OpenAdmission::Admit,
            ),
            (JobPriority::Normal, false, 3, false, OpenAdmission::Admit),
            (JobPriority::Normal, false, 3, true, OpenAdmission::Admit),
            (JobPriority::Critical, true, 0, false, OpenAdmission::Admit),
            (JobPriority::Critical, true, 2, false, OpenAdmission::Admit),
            (JobPriority::Critical, true, 2, true, OpenAdmission::Admit),
            (JobPriority::Critical, true, 3, false, OpenAdmission::Defer),
            (JobPriority::Critical, true, 3, true, OpenAdmission::Defer),
            (
                JobPriority::HighNormal,
                true,
                1,
                false,
                OpenAdmission::Admit,
            ),
            (
                JobPriority::HighNormal,
                true,
                2,
                false,
                OpenAdmission::Defer,
            ),
            (JobPriority::HighNormal, true, 2, true, OpenAdmission::Defer),
            (JobPriority::HighNormal, true, 0, true, OpenAdmission::Defer),
            (JobPriority::Normal, true, 1, false, OpenAdmission::Admit),
            (JobPriority::Normal, true, 2, false, OpenAdmission::Defer),
            (JobPriority::Normal, true, 2, true, OpenAdmission::Defer),
            (JobPriority::Normal, true, 0, true, OpenAdmission::Defer),
        ];

        for (priority, needs_open, in_flight, higher_pending, expected) in cases {
            assert_eq!(
                decide_open_admission(priority, needs_open, in_flight, higher_pending, caps,),
                expected
            );
        }
    }

    #[test]
    fn higher_priority_open_pending_covers_empty_waiting_and_held_documents() {
        let mut critical = std::collections::VecDeque::new();
        let mut high_normal = std::collections::VecDeque::new();
        let worker_documents = vec![None, None, None];
        assert!(!higher_priority_open_pending(
            JobPriority::HighNormal,
            &critical,
            &high_normal,
            &worker_documents,
        ));
        assert!(!higher_priority_open_pending(
            JobPriority::Normal,
            &critical,
            &high_normal,
            &worker_documents,
        ));

        let identity = test_document_identity("waiting.pdf", None);
        let (critical_job, _critical_rx) = make_test_job_for_document(
            JobPriority::Critical,
            PdfRenderValidity::Unscoped,
            identity.clone(),
        );
        critical.push_back(critical_job);
        assert!(higher_priority_open_pending(
            JobPriority::HighNormal,
            &critical,
            &high_normal,
            &worker_documents,
        ));
        assert!(higher_priority_open_pending(
            JobPriority::Normal,
            &critical,
            &high_normal,
            &worker_documents,
        ));

        let held_documents = vec![None, Some(identity), None];
        assert!(!higher_priority_open_pending(
            JobPriority::HighNormal,
            &critical,
            &high_normal,
            &held_documents,
        ));

        critical.clear();
        let identity = test_document_identity("visible.pdf", Some("pw"));
        let (high_job, _high_rx) = make_test_job_for_document(
            JobPriority::HighNormal,
            PdfRenderValidity::Unscoped,
            identity.clone(),
        );
        high_normal.push_back(high_job);
        assert!(higher_priority_open_pending(
            JobPriority::Normal,
            &critical,
            &high_normal,
            &worker_documents,
        ));
        let held_documents = vec![Some(identity), None, None];
        assert!(!higher_priority_open_pending(
            JobPriority::Normal,
            &critical,
            &high_normal,
            &held_documents,
        ));
    }

    #[test]
    fn blocked_lane_records_one_defer_per_decision_regardless_of_length() {
        let mut jobs = std::collections::VecDeque::new();
        for index in 0..500 {
            let identity = test_document_identity(&format!("{index}.pdf"), None);
            let (job, _rx) = make_test_job_for_document(
                JobPriority::Normal,
                PdfRenderValidity::Unscoped,
                identity,
            );
            jobs.push_back(job);
        }

        let decision = decide_lane_dispatch(
            &jobs,
            JobPriority::Normal,
            None,
            open_admission_caps().non_critical,
            false,
            open_admission_caps(),
        );

        assert_eq!(decision.candidate, None);
        assert_eq!(decision.deferred.normal_cap, 1);
        assert_eq!(
            decision.deferred,
            OpenDeferredStats {
                normal_cap: 1,
                ..OpenDeferredStats::default()
            }
        );
    }

    #[test]
    fn worker_document_updates_follow_the_four_state_transition_rules() {
        let original = test_document_identity("original.pdf", None);
        let opened = test_document_identity("opened.pdf", Some("pw"));
        let cases = [
            (
                Some(original.clone()),
                WorkerDocumentUpdate::OpenSucceeded(opened.clone()),
                Some(opened),
            ),
            (
                Some(original.clone()),
                WorkerDocumentUpdate::OpenFailed,
                None,
            ),
            (
                Some(original.clone()),
                WorkerDocumentUpdate::RequestTransportFailed,
                None,
            ),
            (
                Some(original.clone()),
                WorkerDocumentUpdate::RequestStatusError,
                Some(original),
            ),
        ];

        for (current, update, expected) in cases {
            assert_eq!(update_worker_document(current, update), expected);
        }
    }

    #[test]
    fn dispatcher_high_normal_starts_at_normal_lane_cap() {
        let caps = non_critical_lane_caps(5, true);
        assert_eq!(caps.high_normal, 4);
        assert_eq!(caps.normal, 3);
        let queue = empty_queue();
        let (high, _high_rx) = make_test_job(JobPriority::HighNormal, PdfRenderValidity::Unscoped);
        let (normal, _normal_rx) = make_test_job(JobPriority::Normal, PdfRenderValidity::Unscoped);
        let (mtx, _) = &*queue;
        let mut q = mtx.lock().unwrap();
        q.normal_in_flight = caps.normal;
        q.high_normal.push_back(high);
        q.normal.push_back(normal);

        let popped = try_pop_dispatch_job(&mut q, 0, caps, open_admission_caps()).unwrap();

        assert_eq!(popped.job.priority, JobPriority::HighNormal);
        assert_eq!(q.normal_in_flight, caps.high_normal);
        assert_eq!(q.normal.len(), 1);
    }

    #[test]
    fn dispatcher_critical_bypasses_non_critical_lane_caps() {
        let caps = non_critical_lane_caps(5, true);
        let queue = empty_queue();
        let (critical, _critical_rx) =
            make_test_job(JobPriority::Critical, PdfRenderValidity::Unscoped);
        let (high, _high_rx) = make_test_job(JobPriority::HighNormal, PdfRenderValidity::Unscoped);
        let (mtx, _) = &*queue;
        let mut q = mtx.lock().unwrap();
        q.normal_in_flight = caps.high_normal;
        q.critical.push_back(critical);
        q.high_normal.push_back(high);

        let popped = try_pop_dispatch_job(&mut q, 0, caps, open_admission_caps()).unwrap();

        assert_eq!(popped.job.priority, JobPriority::Critical);
        assert_eq!(q.normal_in_flight, caps.high_normal);
        assert_eq!(q.high_normal.len(), 1);
    }

    #[test]
    fn dispatcher_one_worker_keeps_normal_runnable() {
        let caps = non_critical_lane_caps(1, true);
        assert_eq!(caps.high_normal, 1);
        assert_eq!(caps.normal, 1);
        let queue = empty_queue();
        let (normal, _normal_rx) = make_test_job(JobPriority::Normal, PdfRenderValidity::Unscoped);
        let (mtx, _) = &*queue;
        let mut q = mtx.lock().unwrap();
        q.normal.push_back(normal);

        let popped = try_pop_dispatch_job(&mut q, 0, caps, open_admission_caps()).unwrap();

        assert_eq!(popped.job.priority, JobPriority::Normal);
        assert_eq!(q.normal_in_flight, 1);
    }

    #[test]
    fn dispatcher_two_workers_keeps_normal_runnable() {
        let caps = non_critical_lane_caps(2, true);
        assert_eq!(caps.high_normal, 1);
        assert_eq!(caps.normal, 1);
        let queue = empty_queue();
        let (normal, _normal_rx) = make_test_job(JobPriority::Normal, PdfRenderValidity::Unscoped);
        let (mtx, _) = &*queue;
        let mut q = mtx.lock().unwrap();
        q.normal.push_back(normal);

        let popped = try_pop_dispatch_job(&mut q, 0, caps, open_admission_caps()).unwrap();

        assert_eq!(popped.job.priority, JobPriority::Normal);
        assert_eq!(q.normal_in_flight, 1);
    }

    #[test]
    fn supported_three_four_and_ten_worker_pools_have_expected_lane_caps() {
        assert_eq!(
            non_critical_lane_caps(3, true),
            NonCriticalLaneCaps {
                high_normal: 2,
                normal: 1,
            }
        );
        assert_eq!(
            non_critical_lane_caps(4, true),
            NonCriticalLaneCaps {
                high_normal: 3,
                normal: 2,
            }
        );
        assert_eq!(
            non_critical_lane_caps(10, true),
            NonCriticalLaneCaps {
                high_normal: 9,
                normal: 8,
            }
        );
    }

    #[test]
    fn dispatcher_disabled_critical_reservation_keeps_full_high_normal_capacity() {
        let caps = non_critical_lane_caps(5, false);
        assert_eq!(caps.high_normal, 5);
        assert_eq!(caps.normal, 4);
    }

    #[test]
    fn dispatcher_reuses_held_document_when_open_cap_is_full() {
        let lane_caps = non_critical_lane_caps(5, true);
        let open_caps = open_admission_caps();
        let identity = test_document_identity("held.pdf", None);
        let (job, _rx) = make_test_job_for_document(
            JobPriority::Normal,
            PdfRenderValidity::Unscoped,
            identity.clone(),
        );
        let mut q = JobQueue::new(5);
        q.worker_documents[0] = Some(identity);
        q.open_in_flight = open_caps.total;
        q.normal.push_back(job);

        let dispatch = try_pop_dispatch_job(&mut q, 0, lane_caps, open_caps).unwrap();

        assert!(!dispatch.needs_open);
        assert_eq!(q.open_in_flight, open_caps.total);
    }

    #[test]
    fn dispatcher_skips_open_blocked_head_for_reusable_job_behind_it() {
        let lane_caps = non_critical_lane_caps(5, true);
        let open_caps = open_admission_caps();
        let blocked = test_document_identity("blocked.pdf", None);
        let reusable = test_document_identity("reusable.pdf", None);
        let (blocked_job, _blocked_rx) = make_test_job_for_document(
            JobPriority::Normal,
            PdfRenderValidity::Unscoped,
            blocked.clone(),
        );
        let (reusable_job, _reusable_rx) = make_test_job_for_document(
            JobPriority::Normal,
            PdfRenderValidity::Unscoped,
            reusable.clone(),
        );
        let mut q = JobQueue::new(5);
        q.worker_documents[0] = Some(reusable.clone());
        q.open_in_flight = open_caps.total;
        q.normal.push_back(blocked_job);
        q.normal.push_back(reusable_job);

        let dispatch = try_pop_dispatch_job(&mut q, 0, lane_caps, open_caps).unwrap();

        assert_eq!(dispatch.job.document_identity, reusable);
        assert!(!dispatch.needs_open);
        assert_eq!(q.normal.len(), 1);
        assert_eq!(q.normal.front().unwrap().document_identity, blocked);
        assert_eq!(q.open_deferred_since_snapshot.normal_cap, 1);
    }

    #[test]
    fn dispatcher_admits_waiting_open_immediately_after_permit_is_returned() {
        let lane_caps = non_critical_lane_caps(5, true);
        let open_caps = open_admission_caps();
        let identity = test_document_identity("waiting.pdf", None);
        let (job, _rx) =
            make_test_job_for_document(JobPriority::Normal, PdfRenderValidity::Unscoped, identity);
        let mut q = JobQueue::new(5);
        q.open_in_flight = open_caps.non_critical;
        q.normal.push_back(job);

        assert!(try_pop_dispatch_job(&mut q, 0, lane_caps, open_caps).is_none());
        q.open_in_flight = q.open_in_flight.saturating_sub(1);
        let dispatch = try_pop_dispatch_job(&mut q, 0, lane_caps, open_caps).unwrap();

        assert!(dispatch.needs_open);
        assert_eq!(q.open_in_flight, open_caps.non_critical);
    }

    #[test]
    fn open_gate_does_not_bypass_existing_normal_lane_cap() {
        let lane_caps = non_critical_lane_caps(5, true);
        let identity = test_document_identity("held.pdf", None);
        let (job, _rx) = make_test_job_for_document(
            JobPriority::Normal,
            PdfRenderValidity::Unscoped,
            identity.clone(),
        );
        let mut q = JobQueue::new(5);
        q.worker_documents[0] = Some(identity);
        q.normal_in_flight = lane_caps.normal;
        q.normal.push_back(job);

        assert!(try_pop_dispatch_job(&mut q, 0, lane_caps, open_admission_caps()).is_none());
        assert_eq!(q.normal.len(), 1);
        assert_eq!(q.normal_in_flight, lane_caps.normal);
    }

    #[test]
    fn abort_on_cancel_returns_interrupted_immediately() {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut attempts = 0;
        let mut cancelled_attempts = 0;
        let result = wait_for_pool_reply::<Vec<u8>>(
            |timeout| {
                assert_eq!(timeout, std::time::Duration::from_millis(50));
                attempts += 1;
                assert!(
                    attempts <= 2,
                    "abort must not wait for a reply after cancellation"
                );
                if attempts == 2 {
                    cancel.store(true, Ordering::Relaxed);
                    cancelled_attempts += 1;
                }
                Err(mpsc::RecvTimeoutError::Timeout)
            },
            Some(&cancel),
            CancelWaitPolicy::AbortOnCancel,
            None,
        );
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::Interrupted);
        assert_eq!(attempts, 2);
        assert_eq!(cancelled_attempts, 1);
    }

    #[test]
    fn harvest_on_cancel_waits_for_reply() {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut attempts = 0;
        let result = wait_for_pool_reply(
            |_| {
                attempts += 1;
                match attempts {
                    1 => Err(mpsc::RecvTimeoutError::Timeout),
                    2 | 3 => {
                        cancel.store(true, Ordering::Relaxed);
                        Err(mpsc::RecvTimeoutError::Timeout)
                    }
                    4 => Ok(Ok(vec![1, 2, 3])),
                    _ => panic!("must return the harvested reply"),
                }
            },
            Some(&cancel),
            CancelWaitPolicy::HarvestOnCancel,
            None,
        );
        assert_eq!(result.unwrap(), vec![1, 2, 3]);
        assert_eq!(attempts, 4);
    }

    #[test]
    fn harvest_on_cancel_still_returns_on_disconnect() {
        let cancel = Arc::new(AtomicBool::new(true));
        let mut attempts = 0;
        let result = wait_for_pool_reply::<Vec<u8>>(
            |_| {
                attempts += 1;
                match attempts {
                    1 => Err(mpsc::RecvTimeoutError::Timeout),
                    2 => Err(mpsc::RecvTimeoutError::Disconnected),
                    _ => panic!("must return on disconnect"),
                }
            },
            Some(&cancel),
            CancelWaitPolicy::HarvestOnCancel,
            None,
        );
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::Other);
        assert_eq!(attempts, 2);
    }

    // ── promote_to_high_normal tests (JobQueue 直操作で API ロジックを検証) ──
    //
    // 実 pool は起動しない (子プロセス spawn 不要)。JobQueue を直接構築して
    // `promote_to_high_normal_impl` と同等のロジックを mock で再現する。

    fn make_test_job_with_perf_key(
        priority: JobPriority,
        perf_key: Option<&str>,
    ) -> (Job, mpsc::Receiver<std::io::Result<ProcessResponse>>) {
        let (tx, rx) = mpsc::channel();
        let job = Job {
            request: vec![],
            document_identity: test_document_identity("test.pdf", None),
            cancel: None,
            reply: tx,
            priority,
            enqueued_at: std::time::Instant::now(),
            perf_key: perf_key.map(String::from),
            validity: PdfRenderValidity::Unscoped,
        };
        (job, rx)
    }

    /// 実 pool 非起動版の promote ロジック (`promote_to_high_normal_impl` と等価)。
    /// Codex P2-1 対応の HighNormal lane reorder も含む。
    fn promote_in_queue(
        queue: &Arc<(Mutex<JobQueue>, Condvar)>,
        keys: &HashSet<String>,
    ) -> PromoteStats {
        promote_in_queue_for_scope(queue, keys, PromoteScope::GridVisible)
    }

    fn promote_fullscreen_in_queue(
        queue: &Arc<(Mutex<JobQueue>, Condvar)>,
        keys: &HashSet<String>,
    ) -> PromoteStats {
        promote_in_queue_for_scope(queue, keys, PromoteScope::FullscreenCurrent)
    }

    fn promote_in_queue_for_scope(
        queue: &Arc<(Mutex<JobQueue>, Condvar)>,
        keys: &HashSet<String>,
        scope: PromoteScope,
    ) -> PromoteStats {
        promote_queued_jobs(queue, keys, &PdfRenderValidity::Unscoped, scope)
    }

    #[test]
    fn promote_moves_matching_normal_jobs_to_high_normal() {
        let queue = empty_queue();
        let (j1, _rx1) = make_test_job_with_perf_key(JobPriority::Normal, Some("pdf::a.pdf#0"));
        let (j2, _rx2) = make_test_job_with_perf_key(JobPriority::Normal, Some("pdf::b.pdf#0"));
        let (j3, _rx3) = make_test_job_with_perf_key(JobPriority::Normal, Some("pdf::c.pdf#0"));
        {
            let (mtx, _) = &*queue;
            let mut q = mtx.lock().unwrap();
            q.normal.push_back(j1);
            q.normal.push_back(j2);
            q.normal.push_back(j3);
        }
        let mut keys = HashSet::new();
        keys.insert("pdf::a.pdf#0".to_string());
        keys.insert("pdf::c.pdf#0".to_string());
        let stats = promote_in_queue(&queue, &keys);
        assert_eq!(stats.promoted, 2);
        assert_eq!(stats.already_high, 0);
        assert_eq!(stats.not_found_keys, 0);

        let (mtx, _) = &*queue;
        let q = mtx.lock().unwrap();
        assert_eq!(q.high_normal.len(), 2, "promoted jobs moved to high_normal");
        assert_eq!(q.normal.len(), 1, "non-matching job stays in normal");
        // priority field も書き換わっている (P3 polish)
        for j in q.high_normal.iter() {
            assert_eq!(j.priority, JobPriority::HighNormal);
        }
    }

    #[test]
    fn promote_leaves_critical_untouched() {
        let queue = empty_queue();
        let (j_crit, _rx) =
            make_test_job_with_perf_key(JobPriority::Critical, Some("pdf::a.pdf#0"));
        {
            let (mtx, _) = &*queue;
            let mut q = mtx.lock().unwrap();
            q.critical.push_back(j_crit);
        }
        let mut keys = HashSet::new();
        keys.insert("pdf::a.pdf#0".to_string());
        let stats = promote_in_queue(&queue, &keys);
        // Critical は触らない、stats では not_found
        assert_eq!(stats.promoted, 0);
        assert_eq!(stats.already_high, 0);
        assert_eq!(stats.not_found_keys, 1);
        let (mtx, _) = &*queue;
        let q = mtx.lock().unwrap();
        assert_eq!(q.critical.len(), 1, "Critical はそのまま");
    }

    #[test]
    fn fullscreen_promote_moves_normal_and_preserves_higher_priority_jobs() {
        let queue = empty_queue();
        let (normal, _normal_rx) =
            make_test_job_with_perf_key(JobPriority::Normal, Some("pdf::normal.pdf#0"));
        let (high, _high_rx) =
            make_test_job_with_perf_key(JobPriority::HighNormal, Some("pdf::high.pdf#0"));
        let (critical, _critical_rx) =
            make_test_job_with_perf_key(JobPriority::Critical, Some("pdf::critical.pdf#0"));
        {
            let (mtx, _) = &*queue;
            let mut q = mtx.lock().unwrap();
            q.normal.push_back(normal);
            q.high_normal.push_back(high);
            q.critical.push_back(critical);
        }
        let keys = HashSet::from([
            "pdf::normal.pdf#0".to_string(),
            "pdf::high.pdf#0".to_string(),
            "pdf::critical.pdf#0".to_string(),
        ]);

        let stats = promote_fullscreen_in_queue(&queue, &keys);

        assert_eq!(stats.promoted, 1);
        assert_eq!(stats.already_high, 2);
        assert_eq!(stats.not_found_keys, 0);
        let (mtx, _) = &*queue;
        let q = mtx.lock().unwrap();
        assert!(q.normal.is_empty());
        assert_eq!(q.high_normal.len(), 2);
        assert_eq!(q.critical.len(), 1);
        assert_eq!(q.critical[0].priority, JobPriority::Critical);
        assert!(
            q.high_normal
                .iter()
                .all(|job| job.priority == JobPriority::HighNormal)
        );
    }

    #[test]
    fn promote_handles_empty_keys() {
        let queue = empty_queue();
        let (j, _rx) = make_test_job_with_perf_key(JobPriority::Normal, Some("pdf::a.pdf#0"));
        {
            let (mtx, _) = &*queue;
            let mut q = mtx.lock().unwrap();
            q.normal.push_back(j);
        }
        let stats = promote_in_queue(&queue, &HashSet::new());
        assert_eq!(stats.promoted, 0);
        assert_eq!(stats.already_high, 0);
        assert_eq!(stats.not_found_keys, 0);
    }

    #[test]
    fn promote_already_high_not_double_counted() {
        let queue = empty_queue();
        // 既に high_normal に居る match
        let (j_high, _rx1) =
            make_test_job_with_perf_key(JobPriority::HighNormal, Some("pdf::a.pdf#0"));
        // normal にも別の match
        let (j_norm, _rx2) = make_test_job_with_perf_key(JobPriority::Normal, Some("pdf::b.pdf#0"));
        {
            let (mtx, _) = &*queue;
            let mut q = mtx.lock().unwrap();
            q.high_normal.push_back(j_high);
            q.normal.push_back(j_norm);
        }
        let mut keys = HashSet::new();
        keys.insert("pdf::a.pdf#0".to_string());
        keys.insert("pdf::b.pdf#0".to_string());
        let stats = promote_in_queue(&queue, &keys);
        assert_eq!(stats.promoted, 1, "normal → high_normal で 1 件");
        assert_eq!(stats.already_high, 1, "既に high_normal に居たのは 1 件");
        assert_eq!(stats.not_found_keys, 0, "両 key とも pool 内で found");
    }

    #[test]
    fn promote_perf_key_none_safe() {
        let queue = empty_queue();
        let (j_none, _rx) = make_test_job_with_perf_key(JobPriority::Normal, None);
        {
            let (mtx, _) = &*queue;
            let mut q = mtx.lock().unwrap();
            q.normal.push_back(j_none);
        }
        let mut keys = HashSet::new();
        keys.insert("pdf::a.pdf#0".to_string());
        let stats = promote_in_queue(&queue, &keys);
        assert_eq!(stats.promoted, 0);
        let (mtx, _) = &*queue;
        let q = mtx.lock().unwrap();
        assert_eq!(q.normal.len(), 1, "perf_key=None の job はそのまま残る");
    }

    /// **Codex P2-1 対応のテスト**: 旧 HighNormal にスタックしていた stale 物が居るとき、
    /// promote で current visible が前方に寄り、stale が後方に押し下げられる。
    #[test]
    fn promote_reorders_high_normal_current_first_stale_back() {
        let queue = empty_queue();
        // 旧 (stale) HighNormal が 2 件、現在 visible でない key
        let (j_stale_1, _r1) =
            make_test_job_with_perf_key(JobPriority::HighNormal, Some("pdf::stale1.pdf#0"));
        let (j_stale_2, _r2) =
            make_test_job_with_perf_key(JobPriority::HighNormal, Some("pdf::stale2.pdf#0"));
        // 現在 visible な key が高 normal に既に 1 件
        let (j_current_high, _r3) =
            make_test_job_with_perf_key(JobPriority::HighNormal, Some("pdf::a.pdf#0"));
        // Normal lane に visible match 1 件
        let (j_promote, _r4) =
            make_test_job_with_perf_key(JobPriority::Normal, Some("pdf::b.pdf#0"));
        // Normal lane に non-match 1 件
        let (j_normal_other, _r5) =
            make_test_job_with_perf_key(JobPriority::Normal, Some("pdf::c.pdf#0"));
        {
            let (mtx, _) = &*queue;
            let mut q = mtx.lock().unwrap();
            // 順番: stale1, current_high (visible match), stale2 (= 旧コードだと
            // 後方に居る current_high が stale1 の後ろで処理されてしまう)
            q.high_normal.push_back(j_stale_1);
            q.high_normal.push_back(j_current_high);
            q.high_normal.push_back(j_stale_2);
            q.normal.push_back(j_promote);
            q.normal.push_back(j_normal_other);
        }
        let mut keys = HashSet::new();
        keys.insert("pdf::a.pdf#0".to_string());
        keys.insert("pdf::b.pdf#0".to_string());
        let stats = promote_in_queue(&queue, &keys);
        assert_eq!(stats.promoted, 1);
        assert_eq!(stats.already_high, 1);

        // 再構築後の HighNormal lane 順: a (current), b (promoted), stale1, stale2
        let (mtx, _) = &*queue;
        let q = mtx.lock().unwrap();
        let actual_order: Vec<&str> = q
            .high_normal
            .iter()
            .map(|j| j.perf_key.as_deref().unwrap_or(""))
            .collect();
        assert_eq!(
            actual_order,
            vec![
                "pdf::a.pdf#0",
                "pdf::b.pdf#0",
                "pdf::stale1.pdf#0",
                "pdf::stale2.pdf#0",
            ],
            "current が先頭、stale が末尾に並ぶ"
        );
        assert_eq!(q.normal.len(), 1, "non-match Normal は残る");
    }
    /// §1.858 B probe (ignored, prints only): which retained handles block a rename
    /// of the file itself and of its parent folder.
    #[test]
    #[ignore]
    fn handle_858b_probe_retained_handles_vs_rename() {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::Storage::FileSystem::{
            CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_SHARE_DELETE,
            FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        };
        let root = tempfile::tempdir().unwrap();
        let report = |label: &str, from: &Path, to: &Path| {
            let result = fs::rename(from, to);
            eprintln!("858b probe: {label}: {result:?}");
            if result.is_ok() {
                let _ = fs::rename(to, from);
            }
        };
        // (a) Rust File (share R|W|D), as the ZIP directory cache holds it.
        let a = root.path().join("a");
        fs::create_dir(&a).unwrap();
        let zip_path = a.join("book.zip");
        fs::write(&zip_path, b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0").unwrap();
        {
            let _held = fs::File::open(&zip_path).unwrap();
            report(
                "rust File: rename the file itself",
                &zip_path,
                &a.join("book2.zip"),
            );
            report(
                "rust File: rename its parent folder",
                &a,
                &root.path().join("a2"),
            );
        }
        // (b) PDFium in-process document.
        let b = root.path().join("b");
        fs::create_dir(&b).unwrap();
        let pdf_path = b.join("doc.pdf");
        fs::write(&pdf_path, minimal_direction_pdf(None)).unwrap();
        {
            let dll = Path::new("vendor/pdfium/bin");
            let bindings = Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(
                dll.to_str().unwrap(),
            ))
            .unwrap();
            let pdfium = Pdfium::new(bindings);
            let document = pdfium.load_pdf_from_file(&pdf_path, None).unwrap();
            eprintln!("858b probe: pdf pages {}", document.pages().len());
            report(
                "pdfium: rename the file itself",
                &pdf_path,
                &b.join("doc2.pdf"),
            );
            report(
                "pdfium: rename its parent folder",
                &b,
                &root.path().join("b2"),
            );
            drop(document);
        }
        // (c) Directory handle as notify 8.2.2 opens a watched folder.
        let c = root.path().join("c");
        let watched = c.join("watched");
        fs::create_dir_all(&watched).unwrap();
        {
            let wide: Vec<u16> = watched.as_os_str().encode_wide().chain([0]).collect();
            let handle = unsafe {
                CreateFileW(
                    windows::core::PCWSTR(wide.as_ptr()),
                    FILE_LIST_DIRECTORY.0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS,
                    None,
                )
            }
            .unwrap();
            report(
                "dir handle: rename the watched folder",
                &watched,
                &c.join("watched2"),
            );
            report("dir handle: rename its parent", &c, &root.path().join("c2"));
            let child = watched.join("child.txt");
            fs::write(&child, b"x").unwrap();
            report(
                "dir handle: rename a file inside",
                &child,
                &watched.join("child2.txt"),
            );
            let _ = unsafe { CloseHandle(handle) };
        }
    }
}
