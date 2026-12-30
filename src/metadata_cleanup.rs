//! 明示操作による孤児メタデータ整理。
//!
//! `rename_key_migration::STORES` の `orphan_cleanup` 宣言から対象ストアを列挙し、
//! 到達可能な場所の欠落行を分類し、フォルダごと無い行は利用者が選んだときだけ整理する。
//! 外付けドライブ / NAS がオフライン、権限エラー、判定不能なキーは常に残す。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc;

use rusqlite::OpenFlags;
use serde::{Deserialize, Serialize};

use crate::rename_key_migration::{
    STORES, StoreDescriptor, StoreKeyNormalization, StoreMutationEffects,
};

const PHASE_SCANNING: u8 = 1;
const PHASE_DELETING: u8 = 2;

pub(crate) const DELETE_PURGE_JOURNAL_FILE: &str = "delete_purge_journal.json";
static DELETE_PURGE_JOURNAL_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct DeletePurgeJournalEntry {
    path: PathBuf,
    #[serde(default)]
    pdf_paths: Vec<PathBuf>,
}

#[derive(Debug, Default)]
#[allow(dead_code)] // lib target では bin-only App poller が無い
pub(crate) struct DeletePurgeRetryReport {
    pub(crate) attempted: usize,
    pub(crate) purged: usize,
    /// Worker-confirmed absent paths; reconcile live media memory without rereading SQLite.
    pub(crate) removed_paths: Vec<PathBuf>,
    pub(crate) remaining: usize,
    pub(crate) rows: usize,
    pub(crate) errors: Vec<String>,
    pub(crate) store_mutations: crate::rename_key_migration::StoreMutationEffects,
}

#[allow(dead_code)] // lib target では bin-only App poller が無い
pub(crate) struct DeletePurgeRetryPending {
    pub(crate) rx: mpsc::Receiver<DeletePurgeRetryReport>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreCount {
    pub store: String,
    pub rows: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExcludedStore {
    pub store: String,
    pub rows: usize,
    pub reason: String,
}

#[derive(Clone, Debug)]
pub struct CleanupCandidate {
    descriptor_index: usize,
    key: String,
    physical_path: PathBuf,
    rows: usize,
    store: String,
    classification: PathClassification,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingFolderCount {
    /// First observed spelling, kept separately from the normalized grouping key.
    pub group: PathBuf,
    pub rows: usize,
}

#[derive(Clone, Debug, Default)]
pub struct ScanReport {
    pub(crate) idle_hold: Option<Arc<crate::idle_prepare::owner::IdleHold>>,
    pub orphan_by_store: Vec<StoreCount>,
    pub missing_folder_by_store: Vec<StoreCount>,
    /// Sorted by descending row count, then path for stable presentation.
    pub missing_folders: Vec<MissingFolderCount>,
    pub include_missing_folders: bool,
    pub protected_by_store: Vec<StoreCount>,
    pub excluded: Vec<ExcludedStore>,
    pub errors: Vec<String>,
    pub scanned_rows: usize,
    pub candidates: Vec<CleanupCandidate>,
}

impl ScanReport {
    #[allow(dead_code)] // The App cleanup dialog is bin-only.
    pub(crate) fn candidate_keys(&self) -> impl Iterator<Item = &str> {
        self.candidates
            .iter()
            .filter(|candidate| self.includes(candidate))
            .map(|candidate| candidate.key.as_str())
    }

    fn includes(&self, candidate: &CleanupCandidate) -> bool {
        candidate.classification == PathClassification::Orphan
            || (self.include_missing_folders
                && matches!(
                    candidate.classification,
                    PathClassification::MissingFolder { .. }
                ))
    }

    fn selected_candidates(&self) -> impl Iterator<Item = &CleanupCandidate> {
        self.candidates
            .iter()
            .filter(|candidate| self.includes(candidate))
    }

    pub fn missing_folder_total(&self) -> usize {
        self.missing_folder_by_store
            .iter()
            .map(|row| row.rows)
            .sum()
    }

    pub fn selected_total(&self) -> usize {
        self.orphan_total()
            + if self.include_missing_folders {
                self.missing_folder_total()
            } else {
                0
            }
    }

    pub fn orphan_total(&self) -> usize {
        self.orphan_by_store.iter().map(|row| row.rows).sum()
    }

    pub fn protected_total(&self) -> usize {
        self.protected_by_store.iter().map(|row| row.rows).sum()
    }
}

#[derive(Clone, Debug, Default)]
pub struct DeleteReport {
    pub deleted_by_store: Vec<StoreCount>,
    pub protected_after_scan: Vec<StoreCount>,
    pub errors: Vec<String>,
    pub deleted_keys: Vec<String>,
    /// Committed Orphan paths; disk sidecar purge is attempted before returning.
    pub deleted_orphan_paths: Vec<PathBuf>,
    pub canceled: bool,
    pub(crate) store_mutations: StoreMutationEffects,
}

impl DeleteReport {
    pub fn deleted_total(&self) -> usize {
        self.deleted_by_store.iter().map(|row| row.rows).sum()
    }
}

pub enum WorkerResult {
    Scan(ScanReport),
    Delete(DeleteReport),
    ScanCanceled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanupTask {
    Scan,
    Delete,
}

pub struct CleanupProgress {
    phase: AtomicU8,
    processed: AtomicUsize,
    total: AtomicUsize,
    store_index: AtomicUsize,
}

impl CleanupProgress {
    fn new(phase: u8) -> Self {
        Self {
            phase: AtomicU8::new(phase),
            processed: AtomicUsize::new(0),
            total: AtomicUsize::new(0),
            store_index: AtomicUsize::new(0),
        }
    }

    pub fn snapshot(&self) -> (usize, usize, usize, bool) {
        (
            self.processed.load(Ordering::Relaxed),
            self.total.load(Ordering::Relaxed),
            self.store_index.load(Ordering::Relaxed),
            self.phase.load(Ordering::Relaxed) == PHASE_DELETING,
        )
    }
}

pub struct CleanupPending {
    pub(crate) idle_hold: Option<Arc<crate::idle_prepare::owner::IdleHold>>,
    pub task: CleanupTask,
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<CleanupProgress>,
    pub rx: mpsc::Receiver<WorkerResult>,
}

impl CleanupPending {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Shell delete succeeded but one or more metadata stores stayed busy. Record one
/// entry per removed root so the normal orphan safety check can be applied on retry.
pub(crate) fn journal_failed_delete_purge(
    data_dir: &Path,
    removed: &[PathBuf],
    pdf_paths: &[PathBuf],
) -> bool {
    let _guard = DELETE_PURGE_JOURNAL_LOCK.lock().unwrap();
    let mut entries = match load_delete_purge_journal_unlocked(data_dir) {
        Ok(entries) => entries,
        Err(error) => {
            crate::logger::log(format!("[delete-purge] journal load failed: {error}"));
            return false;
        }
    };
    for path in removed {
        let matching_pdf_paths = pdf_paths
            .iter()
            .filter(|pdf| delete_root_contains(path, pdf))
            .cloned()
            .collect::<Vec<_>>();
        if let Some(existing) = entries.iter_mut().find(|entry| entry.path == *path) {
            existing.pdf_paths.extend(matching_pdf_paths);
            existing.pdf_paths.sort();
            existing.pdf_paths.dedup();
        } else {
            entries.push(DeletePurgeJournalEntry {
                path: path.clone(),
                pdf_paths: matching_pdf_paths,
            });
        }
    }
    match save_delete_purge_journal_unlocked(data_dir, &entries) {
        Ok(()) => true,
        Err(error) => {
            crate::logger::log(format!("[delete-purge] journal save failed: {error}"));
            false
        }
    }
}

#[allow(dead_code)] // lib target では bin-only App poller が無い
pub(crate) fn spawn_delete_purge_retry(
    data_dir: PathBuf,
    xmp_tickets: crate::tag_prewarm::XmpRatingTickets,
) -> DeletePurgeRetryPending {
    let (tx, rx) = mpsc::channel();
    let fallback_tx = tx.clone();
    let result = std::thread::Builder::new()
        .name("delete-purge-retry".into())
        .spawn(move || {
            let report = retry_delete_purge_journal_at(&data_dir, &xmp_tickets);
            let _ = tx.send(report);
        });
    if let Err(error) = result {
        let _ = fallback_tx.send(DeletePurgeRetryReport {
            remaining: 1,
            errors: vec![format!("worker spawn failed: {error}")],
            ..Default::default()
        });
    }
    DeletePurgeRetryPending { rx }
}

#[allow(dead_code)] // lib target では bin-only App poller が無い
fn retry_delete_purge_journal_at(
    data_dir: &Path,
    xmp_tickets: &crate::tag_prewarm::XmpRatingTickets,
) -> DeletePurgeRetryReport {
    let snapshot = {
        let _guard = DELETE_PURGE_JOURNAL_LOCK.lock().unwrap();
        match load_delete_purge_journal_unlocked(data_dir) {
            Ok(entries) => entries,
            Err(error) => {
                return DeletePurgeRetryReport {
                    remaining: 1,
                    errors: vec![format!("journal load failed: {error}")],
                    ..Default::default()
                };
            }
        }
    };
    let mut report = DeletePurgeRetryReport {
        attempted: snapshot.len(),
        ..Default::default()
    };
    // The released journal has no Exact/Tree field. Treat every restored root
    // as Tree, and acquire before the orphan filesystem check or any purge.
    let retry_scopes = snapshot
        .iter()
        .map(|entry| crate::delete_worker::DeleteSourceScope::Tree(entry.path.clone()))
        .collect::<Vec<_>>();
    let range_guard =
        match crate::rename_key_migration::acquire_delete_epub_guard(data_dir, &retry_scopes) {
            Ok(guard) => guard,
            Err(error) => {
                crate::logger::log(format!(
                    "delete purge maintenance acquisition failed: {error}"
                ));
                report.errors.push(format!("spread_shift: {error}"));
                return report;
            }
        };
    let mut completed = Vec::new();
    for entry in &snapshot {
        if classify_path(&entry.path) != PathClassification::Orphan {
            report.errors.push(format!(
                "{}: path is present or its parent is unreachable; deferred",
                entry.path.display()
            ));
            continue;
        }
        for (key, ticket) in xmp_tickets {
            if delete_root_contains(&entry.path, Path::new(key)) {
                ticket.store(true, Ordering::Release);
            }
        }
        report.removed_paths.push(entry.path.clone());
        let purge = crate::rename_key_migration::purge_removed_paths_guarded_at(
            data_dir,
            std::slice::from_ref(&entry.path),
            &entry.pdf_paths,
            &range_guard,
        );
        report.rows += purge.rows;
        report.store_mutations.merge(purge.store_mutations);
        if purge.errors.is_empty() {
            report.purged += 1;
            completed.push(entry.clone());
        } else {
            report.errors.extend(purge.errors);
        }
    }

    let _guard = DELETE_PURGE_JOURNAL_LOCK.lock().unwrap();
    let mut current = match load_delete_purge_journal_unlocked(data_dir) {
        Ok(entries) => entries,
        Err(error) => {
            report
                .errors
                .push(format!("journal reload failed: {error}"));
            report.remaining = snapshot.len();
            return report;
        }
    };
    current.retain(|entry| !completed.contains(entry));
    report.remaining = current.len();
    if let Err(error) = save_delete_purge_journal_unlocked(data_dir, &current) {
        report
            .errors
            .push(format!("journal update failed: {error}"));
        report.remaining = current.len().max(1);
    }
    report
}

fn delete_root_contains(root: &Path, candidate: &Path) -> bool {
    let root = crate::adjustment_db::normalize_path(root);
    let candidate = crate::adjustment_db::normalize_path(candidate);
    candidate == root
        || candidate.starts_with(&format!("{root}/"))
        || candidate.starts_with(&format!("{root}::"))
}

fn load_delete_purge_journal_unlocked(
    data_dir: &Path,
) -> std::io::Result<Vec<DeletePurgeJournalEntry>> {
    let path = data_dir.join(DELETE_PURGE_JOURNAL_FILE);
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    serde_json::from_slice(&bytes)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
}

fn save_delete_purge_journal_unlocked(
    data_dir: &Path,
    entries: &[DeletePurgeJournalEntry],
) -> std::io::Result<()> {
    let path = data_dir.join(DELETE_PURGE_JOURNAL_FILE);
    if entries.is_empty() {
        return match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        };
    }
    std::fs::create_dir_all(data_dir)?;
    let bytes = serde_json::to_vec(entries)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, &path).or_else(|error| {
        let _ = std::fs::remove_file(&tmp);
        Err(error)
    })
}

pub fn spawn_scan(data_dir: PathBuf, books_root: PathBuf) -> CleanupPending {
    spawn_scan_with_idle_hold(data_dir, books_root, None)
}

pub(crate) fn spawn_scan_with_idle_hold(
    data_dir: PathBuf,
    books_root: PathBuf,
    idle_hold: Option<Arc<crate::idle_prepare::owner::IdleHold>>,
) -> CleanupPending {
    let cancel = Arc::new(AtomicBool::new(false));
    let progress = Arc::new(CleanupProgress::new(PHASE_SCANNING));
    let (tx, rx) = mpsc::channel();
    let worker_cancel = Arc::clone(&cancel);
    let worker_progress = Arc::clone(&progress);
    let started = spawn_scan_thread(
        data_dir,
        books_root,
        worker_cancel,
        worker_progress,
        tx,
        idle_hold.clone(),
    );
    CleanupPending {
        idle_hold: if started { idle_hold } else { None },
        task: CleanupTask::Scan,
        cancel,
        progress,
        rx,
    }
}
fn spawn_scan_thread(
    data_dir: PathBuf,
    books_root: PathBuf,
    cancel: Arc<AtomicBool>,
    progress: Arc<CleanupProgress>,
    tx: mpsc::Sender<WorkerResult>,
    idle_hold: Option<Arc<crate::idle_prepare::owner::IdleHold>>,
) -> bool {
    let fallback_tx = tx.clone();
    let result = std::thread::Builder::new()
        .name("metadata-cleanup-scan".into())
        .spawn(move || scan_worker(data_dir, books_root, cancel, progress, tx, idle_hold));
    let started = result.is_ok();
    finish_scan_spawn(result, fallback_tx);
    started
}

fn finish_scan_spawn(
    result: std::io::Result<std::thread::JoinHandle<()>>,
    tx: mpsc::Sender<WorkerResult>,
) {
    finish_scan_spawn_result(result.err(), tx);
}

fn finish_scan_spawn_result(error: Option<std::io::Error>, tx: mpsc::Sender<WorkerResult>) {
    if let Some(error) = error {
        let _ = tx.send(WorkerResult::Scan(ScanReport {
            errors: vec![format!("worker spawn failed: {error}")],
            ..Default::default()
        }));
    }
}

fn scan_worker(
    data_dir: PathBuf,
    books_root: PathBuf,
    cancel: Arc<AtomicBool>,
    progress: Arc<CleanupProgress>,
    tx: mpsc::Sender<WorkerResult>,
    idle_hold: Option<Arc<crate::idle_prepare::owner::IdleHold>>,
) {
    if idle_hold
        .as_ref()
        .is_some_and(|hold| !hold.wait_until_quiet(|| cancel.load(Ordering::Acquire)))
    {
        let _ = tx.send(WorkerResult::ScanCanceled);
        return;
    }
    let started = std::time::Instant::now();
    let result = run_scan_at(&data_dir, &books_root, &cancel, &progress);
    crate::perf::emit_ms("metadata_cleanup", "scan", 0, started);
    let message = if cancel.load(Ordering::Acquire) {
        WorkerResult::ScanCanceled
    } else {
        result.map_or(WorkerResult::ScanCanceled, WorkerResult::Scan)
    };
    let _ = tx.send(message);
}

pub fn spawn_delete(
    data_dir: PathBuf,
    books_root: PathBuf,
    mut scan: ScanReport,
) -> CleanupPending {
    scan.candidates = scan.selected_candidates().cloned().collect();
    let cancel = Arc::new(AtomicBool::new(false));
    let progress = Arc::new(CleanupProgress::new(PHASE_DELETING));
    progress
        .total
        .store(scan.selected_total(), Ordering::Relaxed);
    spawn_delete_impl(data_dir, books_root, scan, cancel, progress)
}

fn spawn_delete_impl(
    data_dir: PathBuf,
    books_root: PathBuf,
    scan: ScanReport,
    cancel: Arc<AtomicBool>,
    progress: Arc<CleanupProgress>,
) -> CleanupPending {
    let (tx, rx) = mpsc::channel();
    let worker_cancel = Arc::clone(&cancel);
    let worker_progress = Arc::clone(&progress);
    let fallback_tx = tx.clone();
    spawn_delete_thread(
        data_dir,
        books_root,
        scan,
        worker_cancel,
        worker_progress,
        tx,
        fallback_tx,
    );
    CleanupPending {
        idle_hold: None,
        task: CleanupTask::Delete,
        cancel,
        progress,
        rx,
    }
}

fn spawn_delete_thread(
    data_dir: PathBuf,
    books_root: PathBuf,
    scan: ScanReport,
    cancel: Arc<AtomicBool>,
    progress: Arc<CleanupProgress>,
    tx: mpsc::Sender<WorkerResult>,
    fallback_tx: mpsc::Sender<WorkerResult>,
) {
    #[cfg(test)]
    let test_epoch = crate::page_edit_write_epoch::TestEpochScope::capture();
    let result = std::thread::Builder::new()
        .name("metadata-cleanup-delete".into())
        .spawn(move || {
            #[cfg(test)]
            let _test_epoch = test_epoch.map(crate::page_edit_write_epoch::TestEpochScope::enter);
            delete_worker(data_dir, books_root, scan, cancel, progress, tx)
        });
    if let Err(error) = result {
        let _ = fallback_tx.send(WorkerResult::Delete(DeleteReport {
            errors: vec![format!("worker spawn failed: {error}")],
            ..Default::default()
        }));
    }
}

fn delete_worker(
    data_dir: PathBuf,
    books_root: PathBuf,
    scan: ScanReport,
    cancel: Arc<AtomicBool>,
    progress: Arc<CleanupProgress>,
    tx: mpsc::Sender<WorkerResult>,
) {
    let started = std::time::Instant::now();
    let report = run_delete_at(&data_dir, &books_root, &scan, &cancel, &progress);
    crate::perf::emit_ms("metadata_cleanup", "delete", 0, started);
    if let Some(hold) = &scan.idle_hold {
        use crate::idle_prepare::decision::{Kind, KindSet};
        let rotations = !report.store_mutations.rotation_keys().is_empty();
        let mut kinds = KindSet::empty();
        if report.store_mutations.auto_tag_display_stale() || rotations {
            kinds = kinds.union(KindSet::one(Kind::AutoTag));
        }
        if report.store_mutations.caption_display_stale() || rotations {
            kinds = kinds.union(KindSet::one(Kind::Caption));
        }
        if !kinds.is_empty() {
            hold.invalidate_kinds(kinds);
        }
    }
    drop(scan);
    let _ = tx.send(WorkerResult::Delete(report));
}

fn run_scan_at(
    data_dir: &Path,
    books_root: &Path,
    cancel: &AtomicBool,
    progress: &CleanupProgress,
) -> Option<ScanReport> {
    let mut state = ScanState::default();
    for (index, descriptor) in STORES.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        progress.store_index.store(index, Ordering::Relaxed);
        scan_descriptor(
            data_dir, books_root, index, descriptor, cancel, progress, &mut state,
        );
    }
    state.finish(data_dir)
}

#[derive(Default)]
struct ScanState {
    report: ScanReport,
    orphan: BTreeMap<String, usize>,
    missing: BTreeMap<String, usize>,
    groups: BTreeMap<PathBuf, MissingFolderCount>,
    classifier: PathClassifier,
    protected: BTreeMap<String, usize>,
    excluded: BTreeMap<(String, String), usize>,
}

impl ScanState {
    fn exclude(&mut self, store: &str, reason: &str, rows: usize) {
        *self
            .excluded
            .entry((store.into(), reason.into()))
            .or_default() += rows;
    }

    fn finish(mut self, data_dir: &Path) -> Option<ScanReport> {
        let password_rows = pdf_password_entry_count(&data_dir.join("pdf_passwords.json"));
        self.exclude(
            "PDF パスワード",
            "SHA-256 キーから元 PDF パスを逆引きできないため",
            password_rows,
        );
        self.report.orphan_by_store = counts_to_vec(self.orphan);
        self.report.missing_folder_by_store = counts_to_vec(self.missing);
        self.report.missing_folders = self.groups.into_values().collect();
        self.report
            .missing_folders
            .sort_by(|a, b| b.rows.cmp(&a.rows).then_with(|| a.group.cmp(&b.group)));
        self.report.protected_by_store = counts_to_vec(self.protected);
        self.report.excluded = excluded_to_vec(self.excluded);
        Some(self.report)
    }
}

fn scan_descriptor(
    data_dir: &Path,
    books_root: &Path,
    index: usize,
    descriptor: &StoreDescriptor,
    cancel: &AtomicBool,
    progress: &CleanupProgress,
    state: &mut ScanState,
) {
    if !descriptor.orphan_cleanup {
        return;
    }
    let path = data_dir.join(descriptor.file);
    if !path.exists() {
        return;
    }
    scan_db_path(
        &path, books_root, index, descriptor, cancel, progress, state,
    );
}

fn scan_db_path(
    path: &Path,
    books_root: &Path,
    index: usize,
    descriptor: &StoreDescriptor,
    cancel: &AtomicBool,
    progress: &CleanupProgress,
    state: &mut ScanState,
) {
    let Some(connection) = open_for_scan(path, descriptor, state) else {
        return;
    };
    scan_open_table(
        &connection,
        books_root,
        index,
        descriptor,
        cancel,
        progress,
        state,
    );
}

fn open_for_scan(
    path: &Path,
    descriptor: &StoreDescriptor,
    state: &mut ScanState,
) -> Option<rusqlite::Connection> {
    let connection = if descriptor.file == crate::content_identity::LEDGER_DB_FILE {
        crate::content_identity::open_ledger_connection_at(path)
    } else {
        open_readonly(path).map_err(|error| error.to_string())
    };
    match connection {
        Ok(connection) => {
            if descriptor.file == "book_composition.db" {
                if let Err(error) = crate::book_composition::validate_database_schema(&connection)
                    .and_then(|()| crate::book_composition::validate_database_rows(&connection))
                {
                    state
                        .report
                        .errors
                        .push(format!("{}: {error}", descriptor.file));
                    return None;
                }
            }
            Some(connection)
        }
        Err(error) => {
            state
                .report
                .errors
                .push(format!("{}: {error}", descriptor.file));
            None
        }
    }
}

fn scan_open_table(
    connection: &rusqlite::Connection,
    books_root: &Path,
    index: usize,
    descriptor: &StoreDescriptor,
    cancel: &AtomicBool,
    progress: &CleanupProgress,
    state: &mut ScanState,
) {
    if !table_exists(connection, descriptor.table).unwrap_or(false) {
        return;
    }
    let rows = table_row_count(connection, descriptor.table).unwrap_or(0);
    state.report.scanned_rows += rows;
    progress.total.fetch_add(rows, Ordering::Relaxed);
    scan_table_rows(
        connection, books_root, index, descriptor, cancel, progress, state, rows,
    );
}

fn scan_table_rows(
    connection: &rusqlite::Connection,
    books_root: &Path,
    index: usize,
    descriptor: &StoreDescriptor,
    cancel: &AtomicBool,
    progress: &CleanupProgress,
    state: &mut ScanState,
    rows: usize,
) {
    if let Some(reason) = descriptor_exclusion(descriptor) {
        state.exclude(store_label(descriptor), &reason, rows);
        progress.processed.fetch_add(rows, Ordering::Relaxed);
        return;
    }
    scan_supported_rows(
        connection, books_root, index, descriptor, cancel, progress, state, rows,
    );
}

fn descriptor_exclusion(descriptor: &StoreDescriptor) -> Option<String> {
    descriptor_exclusion_inner(descriptor)
}

fn descriptor_exclusion_inner(descriptor: &StoreDescriptor) -> Option<String> {
    if descriptor.normalization == StoreKeyNormalization::DriveStripped {
        return Some("ドライブ文字を保存しないキーから実体を安全に逆引きできないため".into());
    }
    (descriptor.file == "reading_history.db")
        .then(|| "閲覧履歴は削除済みでも閲覧記録として残す仕様のため".into())
}

fn scan_supported_rows(
    connection: &rusqlite::Connection,
    books_root: &Path,
    index: usize,
    descriptor: &StoreDescriptor,
    cancel: &AtomicBool,
    progress: &CleanupProgress,
    state: &mut ScanState,
    rows: usize,
) {
    let query = scan_query(descriptor);
    let mut statement = match connection.prepare(&query) {
        Ok(statement) => statement,
        Err(error) => {
            state
                .report
                .errors
                .push(format!("{}.{}: {error}", descriptor.file, descriptor.table));
            progress.processed.fetch_add(rows, Ordering::Relaxed);
            return;
        }
    };
    let mapped = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)?.max(0) as usize,
            row.get::<_, Option<String>>(2)?,
        ))
    });
    let Ok(mapped) = mapped else {
        progress.processed.fetch_add(rows, Ordering::Relaxed);
        return;
    };
    for row in mapped {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        match row {
            Ok((key, count, source)) => scan_key(
                books_root,
                index,
                descriptor,
                key,
                count,
                source.as_deref(),
                progress,
                state,
            ),
            Err(error) => state
                .report
                .errors
                .push(format!("{}.{}: {error}", descriptor.file, descriptor.table)),
        }
    }
}

fn scan_query(descriptor: &StoreDescriptor) -> String {
    if descriptor.file == "rating.db" && descriptor.table == "ratings" {
        format!(
            "SELECT {}, COUNT(*), MAX(source_path) FROM {} GROUP BY {}",
            descriptor.column, descriptor.table, descriptor.column
        )
    } else {
        format!(
            "SELECT {}, COUNT(*), NULL FROM {} GROUP BY {}",
            descriptor.column, descriptor.table, descriptor.column
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_key(
    books_root: &Path,
    index: usize,
    descriptor: &StoreDescriptor,
    key: String,
    rows: usize,
    source_path: Option<&str>,
    progress: &CleanupProgress,
    state: &mut ScanState,
) {
    progress.processed.fetch_add(rows, Ordering::Relaxed);
    let store = store_label(descriptor).to_string();
    let Some(path) = physical_path_for_key(&key, source_path) else {
        state.exclude(&store, "キーから絶対パスを安全に復元できないため", rows);
        return;
    };
    let Some(classification) = state.classifier.classify_for_cleanup(&path, books_root) else {
        state.exclude(&store, "製本用の本棚配下は誤削除防止のため対象外", rows);
        return;
    };
    match classification {
        PathClassification::Exists => {}
        PathClassification::Protected => {
            *state.protected.entry(store).or_default() += rows;
        }
        PathClassification::Orphan | PathClassification::MissingFolder { .. } => {
            if let PathClassification::MissingFolder { ref group } = classification {
                *state.missing.entry(store.clone()).or_default() += rows;
                state
                    .groups
                    .entry(PathBuf::from(crate::adjustment_db::normalize_path(group)))
                    .or_insert_with(|| MissingFolderCount {
                        group: group.clone(),
                        rows: 0,
                    })
                    .rows += rows;
            } else {
                *state.orphan.entry(store.clone()).or_default() += rows;
            }
            state.report.candidates.push(CleanupCandidate {
                descriptor_index: index,
                key,
                physical_path: path,
                rows,
                store,
                classification,
            });
        }
    }
}

fn run_delete_at(
    data_dir: &Path,
    books_root: &Path,
    scan: &ScanReport,
    cancel: &AtomicBool,
    progress: &CleanupProgress,
) -> DeleteReport {
    run_delete_with_hook(data_dir, books_root, scan, cancel, progress, || {})
}

fn run_delete_with_hook<F>(
    data_dir: &Path,
    books_root: &Path,
    scan: &ScanReport,
    cancel: &AtomicBool,
    progress: &CleanupProgress,
    after_candidate: F,
) -> DeleteReport
where
    F: FnMut(),
{
    run_delete_with_probe(
        data_dir,
        books_root,
        scan,
        cancel,
        progress,
        after_candidate,
        Box::new(FsProbe),
    )
}

fn run_delete_with_probe<F>(
    data_dir: &Path,
    books_root: &Path,
    scan: &ScanReport,
    cancel: &AtomicBool,
    progress: &CleanupProgress,
    mut after_candidate: F,
    probe: Box<dyn PathProbe>,
) -> DeleteReport
where
    F: FnMut(),
{
    let mut report = DeleteReport::default();
    let mut classifier = PathClassifier::uncached(probe);
    let _shift_maintenance = match crate::spread_shift::maintenance_at(data_dir) {
        Ok(lease) => lease,
        Err(error) => {
            report.errors.push(format!("spread_shift: {error}"));
            return report;
        }
    };
    let _composition_maintenance = match crate::book_composition::maintenance_at(data_dir) {
        Ok(lease) => lease,
        Err(error) => {
            report.errors.push(format!("book_composition: {error}"));
            return report;
        }
    };
    let mut deleted = BTreeMap::<String, usize>::new();
    let mut protected = BTreeMap::<String, usize>::new();
    // One cleanup request can delete from several stores. Keep a prepare from
    // accepting an intermediate mixture between descriptor transactions.
    let page_edit_write = scan
        .selected_candidates()
        .filter_map(|candidate| STORES.get(candidate.descriptor_index))
        .any(|descriptor| {
            matches!(
                descriptor.file,
                "adjustment.db"
                    | "mask.db"
                    | "conceal.db"
                    | "local_adjust.db"
                    | "comic.db"
                    | "export_crop.db"
                    | "view_trim.db"
            )
        })
        .then(|| crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin());
    let trim_book_write = scan
        .selected_candidates()
        .filter_map(|candidate| STORES.get(candidate.descriptor_index))
        .any(|descriptor| descriptor.table == "view_trim_books")
        .then(|| crate::page_edit_write_epoch::VIEW_TRIM_BOOK_WRITES.begin());
    let rating_write = scan
        .selected_candidates()
        .filter_map(|candidate| STORES.get(candidate.descriptor_index))
        .any(|descriptor| descriptor.file == "rating.db")
        .then(|| crate::rating_db::RATING_WRITES.begin());
    let tag_write = scan
        .selected_candidates()
        .filter_map(|candidate| STORES.get(candidate.descriptor_index))
        .any(|descriptor| {
            descriptor
                .tag_write_epoch()
                .is_some_and(|epoch| std::ptr::eq(epoch, &crate::tags_db::TAG_WRITES))
        })
        .then(|| crate::tags_db::TAG_WRITES.begin());
    let auto_tag_write = scan
        .selected_candidates()
        .filter_map(|candidate| STORES.get(candidate.descriptor_index))
        .any(|descriptor| {
            descriptor
                .tag_write_epoch()
                .is_some_and(|epoch| std::ptr::eq(epoch, &crate::auto_tags::AUTO_TAG_WRITES))
        })
        .then(|| crate::auto_tags::AUTO_TAG_WRITES.begin());
    for index in 0..STORES.len() {
        if !STORES[index].orphan_cleanup {
            continue;
        }
        let candidates = scan
            .selected_candidates()
            .filter(|candidate| candidate.descriptor_index == index)
            .collect::<Vec<_>>();
        if candidates.is_empty() {
            continue;
        }
        if cancel.load(Ordering::Relaxed) {
            report.canceled = true;
            break;
        }
        progress.store_index.store(index, Ordering::Relaxed);
        let errors_before = report.errors.len();
        delete_descriptor(
            data_dir,
            books_root,
            &STORES[index],
            &candidates,
            cancel,
            progress,
            &mut after_candidate,
            &mut report,
            &mut deleted,
            &mut protected,
            &mut classifier,
        );
        if STORES[index].file == "spread_shift.db" && report.errors.len() > errors_before {
            _shift_maintenance.invalidate_unknown_failure();
        }
        if report.canceled {
            break;
        }
    }
    report.deleted_by_store = counts_to_vec(deleted);
    report.protected_after_scan = counts_to_vec(protected);
    report.deleted_orphan_paths.sort();
    report.deleted_orphan_paths.dedup();
    let mut sidecar_report = crate::rename_key_migration::PurgeReport::default();
    crate::rename_key_migration::purge_sidecar_backups(
        &report.deleted_orphan_paths,
        &mut sidecar_report,
    );
    for error in &sidecar_report.errors {
        crate::logger::log(format!("[metadata-cleanup] {error}"));
    }
    report.errors.extend(sidecar_report.errors);
    drop(rating_write);
    drop(tag_write);
    drop(auto_tag_write);
    drop(page_edit_write);
    drop(trim_book_write);
    report
}

#[allow(clippy::too_many_arguments)]
fn delete_descriptor<F>(
    data_dir: &Path,
    books_root: &Path,
    descriptor: &StoreDescriptor,
    candidates: &[&CleanupCandidate],
    cancel: &AtomicBool,
    progress: &CleanupProgress,
    after_candidate: &mut F,
    report: &mut DeleteReport,
    deleted: &mut BTreeMap<String, usize>,
    protected: &mut BTreeMap<String, usize>,
    classifier: &mut PathClassifier,
) where
    F: FnMut(),
{
    let path = data_dir.join(descriptor.file);
    let connection = if descriptor.file == crate::content_identity::LEDGER_DB_FILE {
        crate::content_identity::open_ledger_connection_at(&path)
    } else {
        open_for_write(&path).map_err(|error| error.to_string())
    };
    let mut connection = match connection {
        Ok(connection) => connection,
        Err(error) => {
            report.errors.push(format!("{}: {error}", descriptor.file));
            return;
        }
    };
    if descriptor.file == "spread_shift.db" {
        let validation = (|| -> Result<bool, String> {
            let present =
                table_exists(&connection, descriptor.table).map_err(|error| error.to_string())?;
            if present {
                crate::spread_shift::validate_database_rows(&connection)?;
            }
            Ok(present)
        })();
        match validation {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                report.errors.push(format!("{}: {error}", descriptor.file));
                return;
            }
        }
    }
    if descriptor.file == "book_composition.db" {
        if let Err(error) = crate::book_composition::validate_database_schema(&connection)
            .and_then(|()| crate::book_composition::validate_database_rows(&connection))
        {
            report.errors.push(format!("{}: {error}", descriptor.file));
            return;
        }
    }
    let _rating_write =
        (descriptor.file == "rating.db").then(|| crate::rating_db::RATING_WRITES.begin());
    let _tag_write = descriptor.tag_write_epoch().map(|epoch| epoch.begin());
    let _trim_book_write = (descriptor.table == "view_trim_books")
        .then(|| crate::page_edit_write_epoch::VIEW_TRIM_BOOK_WRITES.begin());
    let _page_edit_write = matches!(
        descriptor.file,
        "adjustment.db"
            | "mask.db"
            | "conceal.db"
            | "local_adjust.db"
            | "comic.db"
            | "export_crop.db"
            | "view_trim.db"
    )
    .then(|| crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin());
    let transaction =
        match connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate) {
            Ok(transaction) => transaction,
            Err(error) => {
                report
                    .errors
                    .push(format!("{}.{}: {error}", descriptor.file, descriptor.table));
                return;
            }
        };
    let rotation_snapshot = match crate::rename_key_migration::RotationMutationSnapshot::capture(
        &transaction,
        descriptor,
        candidates.iter().map(|candidate| candidate.key.clone()),
        std::iter::empty(),
    ) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            report
                .errors
                .push(format!("{}.{}: {error}", descriptor.file, descriptor.table));
            return;
        }
    };
    let sql = format!(
        "DELETE FROM {} WHERE {} = ?1",
        descriptor.table, descriptor.column
    );
    let mut committed = Vec::<(&CleanupCandidate, usize)>::new();
    let mut protected_rows = 0usize;
    let mut failed = false;
    for candidate in candidates {
        if cancel.load(Ordering::Relaxed) {
            report.canceled = true;
            break;
        }
        if classifier
            .classify_for_cleanup(&candidate.physical_path, books_root)
            .as_ref()
            != Some(&candidate.classification)
        {
            protected_rows += candidate.rows;
        } else {
            match transaction.execute(&sql, [&candidate.key]) {
                Ok(rows) if rows > 0 => committed.push((candidate, rows)),
                Ok(_) => {}
                Err(error) => {
                    report
                        .errors
                        .push(format!("{}.{}: {error}", descriptor.file, descriptor.table));
                    failed = true;
                    break;
                }
            }
        }
        progress
            .processed
            .fetch_add(candidate.rows, Ordering::Relaxed);
        after_candidate();
    }
    if report.canceled || failed {
        drop(transaction);
        return;
    }
    let rotation_keys = match rotation_snapshot.changed_keys(&transaction) {
        Ok(keys) => keys,
        Err(error) => {
            report
                .errors
                .push(format!("{}.{}: {error}", descriptor.file, descriptor.table));
            return;
        }
    };
    if let Err(error) = transaction.commit() {
        report.errors.push(format!(
            "{}.{} commit: {error}",
            descriptor.file, descriptor.table
        ));
        return;
    }
    report
        .store_mutations
        .record_rows_changed(descriptor, committed.iter().map(|(_, rows)| *rows).sum());
    report.store_mutations.record_rotation_keys(rotation_keys);
    for (candidate, rows) in committed {
        *deleted.entry(candidate.store.clone()).or_default() += rows;
        report.deleted_keys.push(candidate.key.clone());
        if candidate.classification == PathClassification::Orphan {
            report
                .deleted_orphan_paths
                .push(candidate.physical_path.clone());
        }
    }
    if protected_rows > 0 {
        *protected.entry(store_label(descriptor).into()).or_default() += protected_rows;
    }
}

fn open_readonly(path: &Path) -> Result<rusqlite::Connection, rusqlite::Error> {
    let connection = rusqlite::Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    connection.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(connection)
}

fn open_for_write(path: &Path) -> Result<rusqlite::Connection, rusqlite::Error> {
    let connection = rusqlite::Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    connection.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(connection)
}

fn table_exists(connection: &rusqlite::Connection, table: &str) -> Result<bool, rusqlite::Error> {
    connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |row| row.get(0),
    )
}

fn table_row_count(
    connection: &rusqlite::Connection,
    table: &str,
) -> Result<usize, rusqlite::Error> {
    connection.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
        Ok(row.get::<_, i64>(0)?.max(0) as usize)
    })
}

fn pdf_password_entry_count(path: &Path) -> usize {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| {
            serde_json::from_slice::<BTreeMap<String, serde_json::Value>>(&bytes).ok()
        })
        .map(|entries| entries.len())
        .unwrap_or(0)
}

fn counts_to_vec(counts: BTreeMap<String, usize>) -> Vec<StoreCount> {
    counts
        .into_iter()
        .map(|(store, rows)| StoreCount { store, rows })
        .collect()
}

fn excluded_to_vec(counts: BTreeMap<(String, String), usize>) -> Vec<ExcludedStore> {
    counts
        .into_iter()
        .map(|((store, reason), rows)| ExcludedStore {
            store,
            rows,
            reason,
        })
        .collect()
}

fn store_label(descriptor: &StoreDescriptor) -> &'static str {
    store_label_for_file(descriptor.file).unwrap_or(descriptor.file)
}

fn store_label_for_file(file: &str) -> Option<&'static str> {
    Some(match file {
        "folder_order.db" => "手動の並び順",
        "book_composition.db" => "本の構成",
        "settings.db" => "最後まで見た記録",
        "rating.db" => "レーティング",
        "ai_caption.db" => "AI 説明文",
        "transcript.db" => "文字起こし",
        "content_identity.db" => "編集内容の復元用の記録",
        "adjustment.db" => "補正",
        "mask.db" => "消しゴム",
        "conceal.db" => "隠蔽加工",
        "local_adjust.db" => "部分補正",
        "comic.db" => "テキスト注釈",
        "combine.db" => "画像の結合の設定",
        "loop_animation.db" => "ループアニメーションの設定",
        "book_page_origin.db" => "本のページの元の場所",
        "export_crop.db" => "書き出し範囲",
        "edit_preview_cache.db" => "編集後の表示キャッシュ",
        "tags.db" => "タグ",
        "rotation.db" => "回転",
        "view_trim.db" => "表示トリム",
        "video_pins.db" => "動画ピン",
        "video_bookmarks.db" => "動画ブックマーク",
        "folder_thumb_pins.db" => "代表サムネピン",
        "book_resume.db" => "読書位置",
        "spread.db" => "ページ表示モード",
        "spread_shift.db" => "見開きの調整",
        "reading_history.db" => "閲覧履歴",
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PathClassification {
    Exists,
    Orphan,
    MissingFolder { group: PathBuf },
    Protected,
}

fn classify_path(path: &Path) -> PathClassification {
    PathClassifier::uncached(Box::new(FsProbe)).classify(path)
}

#[derive(Clone, Copy, Debug)]
struct PathMetadata {
    directory: bool,
    reparse: bool,
}

/// Keep filesystem errors visible, and allow offline mounts/UNC/drives to be
/// tested without changing the machine's actual volumes or permissions.
trait PathProbe {
    fn symlink_metadata(&mut self, path: &Path) -> Result<PathMetadata, std::io::ErrorKind>;
    fn metadata(&mut self, path: &Path) -> Result<PathMetadata, std::io::ErrorKind>;
}

struct FsProbe;

impl PathMetadata {
    fn from_metadata(metadata: std::fs::Metadata) -> Self {
        #[cfg(windows)]
        let reparse = {
            use std::os::windows::fs::MetadataExt;
            metadata.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
        };
        #[cfg(not(windows))]
        let reparse = metadata.file_type().is_symlink();
        Self {
            directory: metadata.is_dir(),
            reparse,
        }
    }
}

impl PathProbe for FsProbe {
    fn symlink_metadata(&mut self, path: &Path) -> Result<PathMetadata, std::io::ErrorKind> {
        std::fs::symlink_metadata(path)
            .map(PathMetadata::from_metadata)
            .map_err(|error| error.kind())
    }

    fn metadata(&mut self, path: &Path) -> Result<PathMetadata, std::io::ErrorKind> {
        std::fs::metadata(path)
            .map(PathMetadata::from_metadata)
            .map_err(|error| error.kind())
    }
}

#[derive(Clone, Copy)]
enum DirectoryStatus {
    Missing,
    Reachable,
    Protected,
}

struct PathClassifier {
    probe: Box<dyn PathProbe>,
    directories: Option<HashMap<PathBuf, DirectoryStatus>>,
}

impl Default for PathClassifier {
    fn default() -> Self {
        Self {
            probe: Box::new(FsProbe),
            directories: Some(HashMap::new()),
        }
    }
}

impl PathClassifier {
    fn uncached(probe: Box<dyn PathProbe>) -> Self {
        Self {
            probe,
            directories: None,
        }
    }

    fn directory(&mut self, path: &Path) -> DirectoryStatus {
        let key = PathBuf::from(crate::adjustment_db::normalize_path(path));
        if let Some(status) = self.directories.as_ref().and_then(|cache| cache.get(&key)) {
            return *status;
        }
        let status = match self.probe.symlink_metadata(path) {
            Err(std::io::ErrorKind::NotFound) => DirectoryStatus::Missing,
            Err(_) => DirectoryStatus::Protected,
            Ok(metadata) => {
                let reachable = if metadata.reparse {
                    self.probe
                        .metadata(path)
                        .is_ok_and(|target| target.directory)
                } else {
                    metadata.directory
                };
                if reachable {
                    DirectoryStatus::Reachable
                } else {
                    DirectoryStatus::Protected
                }
            }
        };
        if let Some(cache) = self.directories.as_mut() {
            cache.insert(key, status);
        }
        status
    }

    fn classify(&mut self, path: &Path) -> PathClassification {
        if !path.is_absolute() {
            return PathClassification::Protected;
        }
        match self.probe.metadata(path) {
            Ok(_) => return PathClassification::Exists,
            Err(std::io::ErrorKind::NotFound) => {}
            Err(_) => return PathClassification::Protected,
        }
        let mut child = path;
        while let Some(parent) = child.parent() {
            match self.directory(parent) {
                DirectoryStatus::Missing => child = parent,
                DirectoryStatus::Protected => return PathClassification::Protected,
                DirectoryStatus::Reachable => {
                    return if child == path {
                        PathClassification::Orphan
                    } else {
                        PathClassification::MissingFolder {
                            group: child.to_path_buf(),
                        }
                    };
                }
            }
        }
        PathClassification::Protected
    }

    /// None excludes a still-present managed book without misclassifying its
    /// missing pages as existing physical paths.
    fn classify_for_cleanup(
        &mut self,
        path: &Path,
        books_root: &Path,
    ) -> Option<PathClassification> {
        if !is_under_bookshelf(path, books_root) {
            return Some(self.classify(path));
        }
        // Use the containment rule's normalization, then compare components so
        // trailing separators do not matter. Keep the original ancestor for display.
        let root = PathBuf::from(crate::search_index_db::normalize_path(books_root));
        let Some(book) = path.ancestors().find(|ancestor| {
            ancestor.parent().is_some_and(|parent| {
                let parent = PathBuf::from(crate::search_index_db::normalize_path(parent));
                parent.components().eq(root.components())
            })
        }) else {
            return None; // The shelf itself stays excluded.
        };
        match self.directory(book) {
            DirectoryStatus::Reachable => None,
            DirectoryStatus::Protected => Some(PathClassification::Protected),
            DirectoryStatus::Missing => Some(match self.classify(path) {
                PathClassification::Orphan => PathClassification::MissingFolder {
                    group: book.to_path_buf(),
                },
                classification => classification,
            }),
        }
    }
}

fn physical_path_for_key(key: &str, source_path: Option<&str>) -> Option<PathBuf> {
    let raw = source_path
        .filter(|path| !path.trim().is_empty())
        .unwrap_or_else(|| key.split_once("::").map(|(root, _)| root).unwrap_or(key));
    let path = PathBuf::from(raw);
    if !path.is_absolute() {
        return None;
    }
    if matches!(path.try_exists(), Ok(true)) {
        return Some(path);
    }
    let mut prefix = PathBuf::new();
    for component in path.components() {
        prefix.push(component.as_os_str());
        let Some(extension) = prefix.extension().and_then(|extension| extension.to_str()) else {
            continue;
        };
        if crate::archive_converter::ArchiveFormat::nested_from_extension(extension).is_none() {
            continue;
        }
        if !prefix.is_dir() {
            return Some(prefix);
        }
    }
    Some(path)
}

fn is_under_bookshelf(path: &Path, books_root: &Path) -> bool {
    !books_root.as_os_str().is_empty() && crate::books::path_is_under_or_equal(path, books_root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_label_981_covers_every_registered_store() {
        for descriptor in STORES {
            let label = store_label_for_file(descriptor.file).unwrap_or_else(|| {
                panic!(
                    "missing cleanup label for {}.{}",
                    descriptor.file, descriptor.table
                )
            });
            assert_eq!(store_label(descriptor), label);
            assert_ne!(label, descriptor.file);
        }
    }

    #[test]
    fn store_label_981_labels_are_nonempty_and_contain_no_db_extension() {
        for descriptor in STORES {
            let label = store_label(descriptor);
            assert!(!label.trim().is_empty(), "{}", descriptor.file);
            assert!(!label.contains(".db"), "{}: {label}", descriptor.file);
        }
    }

    #[test]
    fn store_label_981_pdf_password_exclusion_uses_display_label() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(
            temp.path().join("pdf_passwords.json"),
            br#"{"hash":"secret"}"#,
        )
        .unwrap();

        // PDF passwords are the only breakdown label not supplied by store_label.
        let report = ScanState::default().finish(temp.path()).unwrap();
        assert_eq!(report.excluded.len(), 1);
        let entry = &report.excluded[0];
        assert_eq!(entry.store, "PDF パスワード");
        assert_eq!(entry.rows, 1);
        assert!(!entry.store.trim().is_empty());
        assert!(!entry.store.contains(".db"));
        assert!(!entry.store.contains("pdf_passwords.json"));
    }

    #[derive(Clone, Default)]
    struct ProbeFixture {
        links: HashMap<PathBuf, Result<PathMetadata, std::io::ErrorKind>>,
        targets: HashMap<PathBuf, Result<PathMetadata, std::io::ErrorKind>>,
        calls: std::rc::Rc<std::cell::RefCell<HashMap<(PathBuf, bool), usize>>>,
    }

    impl ProbeFixture {
        fn key(path: &Path) -> PathBuf {
            PathBuf::from(crate::adjustment_db::normalize_path(path))
        }

        fn directory(&mut self, path: &Path) {
            self.links.insert(
                Self::key(path),
                Ok(PathMetadata {
                    directory: true,
                    reparse: false,
                }),
            );
        }

        fn calls(&self, path: &Path, follow: bool) -> usize {
            self.calls
                .borrow()
                .get(&(Self::key(path), follow))
                .copied()
                .unwrap_or(0)
        }

        fn classifier(&self, cached: bool) -> PathClassifier {
            PathClassifier {
                probe: Box::new(self.clone()),
                directories: cached.then(HashMap::new),
            }
        }
    }

    impl PathProbe for ProbeFixture {
        fn symlink_metadata(&mut self, path: &Path) -> Result<PathMetadata, std::io::ErrorKind> {
            let key = Self::key(path);
            *self
                .calls
                .borrow_mut()
                .entry((key.clone(), false))
                .or_default() += 1;
            self.links
                .get(&key)
                .copied()
                .unwrap_or(Err(std::io::ErrorKind::NotFound))
        }

        fn metadata(&mut self, path: &Path) -> Result<PathMetadata, std::io::ErrorKind> {
            let key = Self::key(path);
            *self
                .calls
                .borrow_mut()
                .entry((key.clone(), true))
                .or_default() += 1;
            self.targets
                .get(&key)
                .copied()
                .unwrap_or(Err(std::io::ErrorKind::NotFound))
        }
    }

    #[test]
    fn injected_probe_protects_disconnected_mounts_and_errors_and_preserves_reparse_orphans() {
        use std::io::ErrorKind;
        let temp = tempfile::tempdir().unwrap();
        let mount = temp.path().join("mount");
        let path = mount.join("missing").join("page.jpg");
        for target in [
            Err(ErrorKind::NotFound),
            Err(ErrorKind::PermissionDenied),
            Ok(PathMetadata {
                directory: false,
                reparse: false,
            }),
            Ok(PathMetadata {
                directory: true,
                reparse: false,
            }),
        ] {
            let mut probe = ProbeFixture::default();
            probe.directory(temp.path());
            probe.links.insert(
                ProbeFixture::key(&mount),
                Ok(PathMetadata {
                    directory: true,
                    reparse: true,
                }),
            );
            probe.targets.insert(ProbeFixture::key(&mount), target);
            let mut classifier = probe.classifier(false);
            if target.is_ok_and(|metadata| metadata.directory) {
                assert_eq!(
                    classifier.classify(&path),
                    PathClassification::MissingFolder {
                        group: mount.join("missing")
                    }
                );
                assert_eq!(
                    classifier.classify(&mount.join("page.jpg")),
                    PathClassification::Orphan
                );
            } else {
                assert_eq!(classifier.classify(&path), PathClassification::Protected);
                assert_eq!(
                    classifier.classify(&mount.join("page.jpg")),
                    PathClassification::Protected
                );
            }
        }
        for error in [
            ErrorKind::PermissionDenied,
            ErrorKind::Other,
            ErrorKind::NotADirectory,
        ] {
            let mut probe = ProbeFixture::default();
            probe.directory(temp.path());
            probe.links.insert(ProbeFixture::key(&mount), Err(error));
            assert_eq!(
                probe.classifier(false).classify(&path),
                PathClassification::Protected
            );
            probe.targets.insert(ProbeFixture::key(&path), Err(error));
            assert_eq!(
                probe.classifier(false).classify(&path),
                PathClassification::Protected
            );
        }
        let mut probe = ProbeFixture::default();
        probe.directory(temp.path());
        probe.links.insert(
            ProbeFixture::key(&mount),
            Ok(PathMetadata {
                directory: false,
                reparse: false,
            }),
        );
        assert_eq!(
            probe.classifier(false).classify(&path),
            PathClassification::Protected
        );
        assert_eq!(
            ProbeFixture::default().classifier(false).classify(&path),
            PathClassification::Protected
        );
        assert_eq!(
            probe
                .classifier(false)
                .classify(Path::new("relative/file.jpg")),
            PathClassification::Protected
        );
    }

    #[cfg(windows)]
    #[test]
    fn injected_probe_protects_unc_and_disconnected_mapped_drive_without_real_io() {
        for root in [PathBuf::from("Z:/"), PathBuf::from(r"\\server\share\")] {
            let path = root.join("gone/page.jpg");
            for error in [
                std::io::ErrorKind::NotFound,
                std::io::ErrorKind::PermissionDenied,
                std::io::ErrorKind::Other,
            ] {
                let mut probe = ProbeFixture::default();
                probe.links.insert(ProbeFixture::key(&root), Err(error));
                assert_eq!(
                    probe.classifier(false).classify(&path),
                    PathClassification::Protected
                );
            }
        }
    }

    #[test]
    fn scan_caches_directories_across_stores_and_groups_rows_but_keeps_offline_protected() {
        let temp = tempfile::tempdir().unwrap();
        let group = temp.path().join("Gone");
        let offline = temp.path().join("offline");
        let mut probe = ProbeFixture::default();
        probe.directory(temp.path());
        probe.links.insert(
            ProbeFixture::key(&offline),
            Err(std::io::ErrorKind::PermissionDenied),
        );
        let mut state = ScanState {
            classifier: probe.classifier(true),
            ..Default::default()
        };
        for (file, table, rows) in [
            ("rating.db", "ratings", 2),
            ("adjustment.db", "page_params", 3),
        ] {
            let index = descriptor_index(file, table);
            let page = group.join("child/page.jpg");
            // The second store uses the same folder's normalized DB spelling.
            let page = if file == "rating.db" {
                page
            } else {
                ProbeFixture::key(&page)
            };
            scan_key(
                Path::new(""),
                index,
                &STORES[index],
                page.to_string_lossy().into_owned(),
                rows,
                None,
                &progress(PHASE_SCANNING),
                &mut state,
            );
            scan_key(
                Path::new(""),
                index,
                &STORES[index],
                offline.join("page.jpg").to_string_lossy().into_owned(),
                1,
                None,
                &progress(PHASE_SCANNING),
                &mut state,
            );
        }
        let larger_group = temp.path().join("z-larger");
        let index = descriptor_index("rating.db", "ratings");
        scan_key(
            Path::new(""),
            index,
            &STORES[index],
            larger_group.join("page.jpg").to_string_lossy().into_owned(),
            7,
            None,
            &progress(PHASE_SCANNING),
            &mut state,
        );
        assert_eq!(probe.calls(&group.join("child"), false), 1);
        assert_eq!(probe.calls(&group, false), 1);
        assert_eq!(probe.calls(temp.path(), false), 1);
        assert_eq!(probe.calls(&offline, false), 1);
        let report = state.finish(temp.path()).unwrap();
        assert_eq!(report.missing_folder_total(), 12);
        assert_eq!(report.protected_total(), 2);
        assert_eq!(
            report.missing_folders,
            vec![
                MissingFolderCount {
                    group: larger_group,
                    rows: 7
                },
                MissingFolderCount { group, rows: 5 },
            ]
        );
        assert_eq!(report.selected_total(), 0);
        assert_eq!(report.candidate_keys().count(), 0);
    }

    #[test]
    fn bookshelf_cleanup_ignores_trailing_separators_case_and_separator_style() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = temp.path().join("Books");
        let missing_book = shelf.join("MissingBook");
        let missing_page = missing_book.join("page.jpg");
        let kept_book = shelf.join("KeptBook");
        let kept_page = kept_book.join("page.jpg");
        let mut probe = ProbeFixture::default();
        probe.directory(&shelf);
        probe.directory(&kept_book);
        let normalized = crate::search_index_db::normalize_path(&shelf);
        for (separator, suffix) in [("\\", "\\"), ("/", "/"), ("\\", ""), ("/", "")] {
            for uppercase in [false, true] {
                let spelling = if uppercase {
                    normalized.to_uppercase()
                } else {
                    normalized.clone()
                };
                let root = PathBuf::from(format!("{}{suffix}", spelling.replace('/', separator)));
                let mut classifier = probe.classifier(false);
                for path in [&missing_book, &missing_page] {
                    assert!(is_under_bookshelf(path, &root), "{}", root.display());
                    assert_eq!(
                        classifier.classify_for_cleanup(path, &root),
                        Some(PathClassification::MissingFolder {
                            group: missing_book.clone()
                        }),
                        "root={} path={}",
                        root.display(),
                        path.display(),
                    );
                }
                assert!(is_under_bookshelf(&kept_page, &root));
                assert_eq!(
                    classifier.classify_for_cleanup(&kept_page, &root),
                    None,
                    "{}",
                    root.display()
                );
            }
        }
    }

    #[test]
    fn bookshelf_missing_root_and_book_keys_are_opt_in_and_offline_books_are_protected() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = temp.path().join("Books");
        let book = shelf.join("Book");
        let page = book.join("page.jpg");
        let mut probe = ProbeFixture::default();
        probe.directory(temp.path());
        for path in [&book, &page] {
            assert_eq!(
                probe.classifier(false).classify_for_cleanup(path, &shelf),
                Some(PathClassification::MissingFolder {
                    group: shelf.clone()
                })
            );
        }
        probe.directory(&shelf);
        for path in [&book, &page] {
            let Some(PathClassification::MissingFolder { group }) =
                probe.classifier(false).classify_for_cleanup(path, &shelf)
            else {
                panic!("missing book expected")
            };
            assert_eq!(group, book);
        }
        probe.directory(&book);
        assert_eq!(
            probe.classifier(false).classify_for_cleanup(&page, &shelf),
            None
        );
        probe.links.insert(
            ProbeFixture::key(&book),
            Err(std::io::ErrorKind::PermissionDenied),
        );
        assert_eq!(
            probe.classifier(false).classify_for_cleanup(&page, &shelf),
            Some(PathClassification::Protected)
        );
    }

    fn progress(phase: u8) -> CleanupProgress {
        CleanupProgress::new(phase)
    }

    fn descriptor_index(file: &str, table: &str) -> usize {
        STORES
            .iter()
            .position(|descriptor| descriptor.file == file && descriptor.table == table)
            .unwrap()
    }

    #[test]
    fn idle_prepare_cleanup_deletion_invalidates_only_committed_auto_tag_rows() {
        for changed in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let (release, exit) = app.start_blocked_idle_prepare_for_test();
            let dir = tempfile::tempdir().unwrap();
            let missing = dir.path().join("fiction.png");
            let key = crate::tags_db::item_key_for_path(&missing);
            let db = crate::tags_db::TagsDb::open_at(&dir.path().join("tags.db")).unwrap();
            if changed {
                db.connection()
                    .execute(
                        "INSERT INTO auto_tag_hidden VALUES (?1, 'fiction', 1)",
                        [&key],
                    )
                    .unwrap();
            }
            drop(db);
            let hold = Arc::new(app.idle_prepare.owner.hold());
            app.idle_prepare.stop();
            release.send(()).unwrap();
            exit.recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            let scan = ScanReport {
                idle_hold: Some(hold),
                candidates: vec![CleanupCandidate {
                    descriptor_index: descriptor_index("tags.db", "auto_tag_hidden"),
                    key,
                    physical_path: missing,
                    rows: 1,
                    store: "tags".into(),
                    classification: PathClassification::Orphan,
                }],
                ..Default::default()
            };
            let pending = spawn_delete(
                dir.path().to_path_buf(),
                dir.path().join("fictional-books"),
                scan,
            );
            let WorkerResult::Delete(report) = pending
                .rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap()
            else {
                panic!("expected delete report");
            };
            assert!(report.errors.is_empty(), "{:?}", report.errors);
            assert_eq!(report.store_mutations.auto_tag_display_stale(), changed);
            assert_eq!(
                app.idle_prepare.owner.auto_tag_reset_pending_for_test(),
                changed
            );
            assert!(!app.idle_prepare.owner.reset_pending_for_test());
            assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
        }
    }

    #[test]
    fn idle_prepare_cleanup_deletion_invalidates_only_committed_caption_rows() {
        use crate::idle_prepare::decision::{Kind, KindSet};
        for changed in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let (release, exit) = app.start_blocked_idle_prepare_for_test();
            let dir = tempfile::tempdir().unwrap();
            let missing = dir.path().join("fiction.png");
            let key = crate::ai_caption_db::CaptionDb::normalize_path(&missing);
            let path = dir.path().join("ai_caption.db");
            drop(crate::ai_caption_db::CaptionDb::open_at(&path).unwrap());
            if changed {
                let conn = rusqlite::Connection::open(&path).unwrap();
                conn.execute("INSERT INTO captions (item_key, mtime_ms, size, model_id, prompt_version, lang, caption, visible_text, keywords, cover_ref, status, created_at) VALUES (?1, 0, 0, 'fiction', 1, 'ja', 'caption', '', '[]', '', 'ok', 0)", [&key]).unwrap();
            }
            let hold = Arc::new(app.idle_prepare.owner.hold());
            app.idle_prepare.stop();
            release.send(()).unwrap();
            exit.recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            let scan = ScanReport {
                idle_hold: Some(hold),
                candidates: vec![CleanupCandidate {
                    descriptor_index: descriptor_index("ai_caption.db", "captions"),
                    key,
                    physical_path: missing,
                    rows: 1,
                    store: "AI 説明文".into(),
                    classification: PathClassification::Orphan,
                }],
                ..Default::default()
            };
            let pending = spawn_delete(
                dir.path().to_path_buf(),
                dir.path().join("fictional-books"),
                scan,
            );
            let WorkerResult::Delete(report) = pending
                .rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap()
            else {
                panic!("expected delete report")
            };
            assert!(report.errors.is_empty(), "{:?}", report.errors);
            assert_eq!(report.store_mutations.caption_display_stale(), changed);
            assert_eq!(
                app.idle_prepare
                    .owner
                    .review_pending_for_test(KindSet::one(Kind::Caption)),
                changed
            );
            assert!(!app.idle_prepare.owner.auto_tag_reset_pending_for_test());
            assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
        }
    }

    #[test]
    fn auto_tag_only_cleanup_preserves_hand_tag_epoch_and_manual_cleanup_invalidates_it() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();
        let missing = temp.path().join("missing.jpg");
        let key = crate::tags_db::item_key_for_path(&missing);
        db.connection()
            .execute(
                "INSERT INTO auto_tag_hidden VALUES (?1, 'hidden', 1)",
                [&key],
            )
            .unwrap();
        let scan = |table| ScanReport {
            candidates: vec![CleanupCandidate {
                descriptor_index: descriptor_index("tags.db", table),
                key: key.clone(),
                physical_path: missing.clone(),
                rows: 1,
                store: "タグ".into(),
                classification: PathClassification::Orphan,
            }],
            ..ScanReport::default()
        };
        let hand_before = crate::tags_db::TAG_WRITES.sample();
        let auto_before = crate::auto_tags::AUTO_TAG_WRITES.sample();
        let report = run_delete_with_hook(
            temp.path(),
            &temp.path().join("books"),
            &scan("auto_tag_hidden"),
            &AtomicBool::new(false),
            &progress(PHASE_DELETING),
            || {
                assert!(crate::tags_db::TAG_WRITES.accepts(hand_before));
                assert!(crate::auto_tags::AUTO_TAG_WRITES.sample().active_writers > 0);
            },
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.deleted_total(), 1);
        assert_eq!(crate::tags_db::TAG_WRITES.sample(), hand_before);
        assert!(!crate::auto_tags::AUTO_TAG_WRITES.accepts(auto_before));
        db.set_item_tags(&key, ["manual"], crate::tags_db::source::EDIT)
            .unwrap();
        let hand_before = crate::tags_db::TAG_WRITES.sample();
        let auto_before = crate::auto_tags::AUTO_TAG_WRITES.sample();
        let report = run_delete_at(
            temp.path(),
            &temp.path().join("books"),
            &scan("item_tags"),
            &AtomicBool::new(false),
            &progress(PHASE_DELETING),
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.deleted_total(), 1);
        assert!(!crate::tags_db::TAG_WRITES.accepts(hand_before));
        assert_eq!(crate::auto_tags::AUTO_TAG_WRITES.sample(), auto_before);
    }

    #[test]
    fn view_trim_book_cleanup_advances_book_write_epoch() {
        use crate::page_edit_write_epoch::VIEW_TRIM_BOOK_WRITES;
        use crate::view_trim::{ViewTrimBookPreference, ViewTrimBookState};
        use crate::view_trim_db::{ViewTrimBookLoad, ViewTrimDb};

        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("missing-book");
        let key = crate::path_key::normalize(&missing);
        let db = ViewTrimDb::open_at(&temp.path().join("view_trim.db")).unwrap();
        db.set_book_state(
            &missing,
            None,
            ViewTrimBookState {
                preference: ViewTrimBookPreference::Manual,
                ..Default::default()
            },
        )
        .unwrap();

        // Drive-stripped stores are excluded by the scanner, so supply the deletion candidate directly.
        let scan = ScanReport {
            candidates: vec![CleanupCandidate {
                descriptor_index: descriptor_index("view_trim.db", "view_trim_books"),
                key,
                physical_path: missing.clone(),
                rows: 1,
                store: "表示トリム".into(),
                classification: PathClassification::Orphan,
            }],
            ..ScanReport::default()
        };
        let before = VIEW_TRIM_BOOK_WRITES.sample();
        assert_eq!(before.active_writers, 0);
        let mut observed_write = false;
        let report = run_delete_with_hook(
            temp.path(),
            &temp.path().join("books"),
            &scan,
            &AtomicBool::new(false),
            &progress(PHASE_DELETING),
            || {
                observed_write = true;
                assert!(VIEW_TRIM_BOOK_WRITES.sample().active_writers > 0);
            },
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.deleted_total(), 1);
        assert!(observed_write);
        assert!(matches!(
            db.load_book_preference_with_fallback(&missing, None),
            ViewTrimBookLoad::Missing
        ));
        let after = VIEW_TRIM_BOOK_WRITES.sample();
        assert_eq!(after.active_writers, 0);
        assert!(after.completed_writes > before.completed_writes);
    }

    #[test]
    fn auto_tag_cleanup_removes_result_rows_with_terms_and_keeps_dictionary() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let existing = temp.path().join("existing.jpg");
        let missing = temp.path().join("missing.jpg");
        std::fs::write(&existing, b"image").unwrap();
        let db = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();
        let conn = db.connection();
        let existing_key = crate::tags_db::item_key_for_path(&existing);
        let missing_key = crate::tags_db::item_key_for_path(&missing);
        for key in [&existing_key, &missing_key] {
            conn.execute(
                "INSERT INTO auto_tag_items (item_key, run_id, model_id, vocab_version, score_floor,
                 rating_general, rating_sensitive, rating_questionable, rating_explicit, created_at)
                 VALUES (?1, 1, 'model', 'vocab', 0.2, 0.7, 0.1, 0.1, 0.1, 1)",
                [key],
            )
            .unwrap();
            crate::auto_tag_store::test_set_tags(
                conn,
                key,
                &[
                    ("general_tag", "general", 0.812345678901),
                    ("character_tag", "character", 0.6),
                ],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO auto_tag_hidden VALUES (?1, 'general_tag', 1)",
            [&missing_key],
        )
        .unwrap();
        let existing_terms: Vec<u8> = conn
            .query_row(
                "SELECT terms FROM auto_tag_items WHERE item_key = ?1",
                [&existing_key],
                |row| row.get(0),
            )
            .unwrap();
        let scan = run_scan_at(
            temp.path(),
            Path::new(""),
            &AtomicBool::new(false),
            &progress(PHASE_SCANNING),
        )
        .unwrap();
        assert_eq!(
            scan.scanned_rows, 3,
            "one result row per item plus exclusions"
        );
        assert_eq!(scan.orphan_total(), 2);
        let report = run_delete_at(
            temp.path(),
            Path::new(""),
            &scan,
            &AtomicBool::new(false),
            &progress(PHASE_DELETING),
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.deleted_total(), 2);
        for table in ["auto_tag_items", "auto_tag_hidden"] {
            assert_eq!(
                conn.query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE item_key = ?1"),
                    [&missing_key],
                    |row| row.get::<_, usize>(0),
                )
                .unwrap(),
                0
            );
        }
        assert_eq!(
            conn.query_row(
                "SELECT terms FROM auto_tag_items WHERE item_key = ?1",
                [&existing_key],
                |row| row.get::<_, Vec<u8>>(0),
            )
            .unwrap(),
            existing_terms
        );
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM auto_tag_terms", [], |row| row
                .get::<_, usize>(0))
                .unwrap(),
            2,
            "cleanup preserves dictionary IDs used by surviving result rows"
        );
        assert_eq!(
            crate::auto_tag_store::read(conn, "main", &existing_terms)
                .unwrap()
                .len(),
            2
        );
    }

    fn create_table(data_dir: &Path, descriptor: &StoreDescriptor) -> rusqlite::Connection {
        if descriptor.file == "book_composition.db" {
            crate::book_composition::initialize_database_at(&data_dir.join(descriptor.file))
                .unwrap();
            return rusqlite::Connection::open(data_dir.join(descriptor.file)).unwrap();
        }
        if descriptor.file == "spread_shift.db" {
            crate::spread_shift::initialize_database_at(&data_dir.join(descriptor.file)).unwrap();
            return rusqlite::Connection::open(data_dir.join(descriptor.file)).unwrap();
        }
        let connection = rusqlite::Connection::open(data_dir.join(descriptor.file)).unwrap();
        connection
            .execute(
                &format!(
                    "CREATE TABLE IF NOT EXISTS {} ({} TEXT)",
                    descriptor.table, descriptor.column
                ),
                [],
            )
            .unwrap();
        if descriptor.file == "rating.db" {
            let _ = connection.execute("ALTER TABLE ratings ADD COLUMN source_path TEXT", []);
        }
        connection
    }

    fn insert_key(data_dir: &Path, index: usize, key: &str) {
        let descriptor = &STORES[index];
        let connection = create_table(data_dir, descriptor);
        if descriptor.file == "book_composition.db" {
            let composition = crate::book_composition::fixtures::four_page_book(
                crate::book_composition::ReadingDirection::Ltr,
            );
            crate::book_composition::store::replace_row_in(
                &connection,
                "book_compositions",
                key,
                &crate::book_composition::PageDomain::Document,
                &composition,
            )
            .unwrap();
            return;
        }
        if descriptor.file == "spread_shift.db" {
            let reference =
                crate::spread_shift::SpreadShiftPageRef::ArchiveEntry("missing.jpg".into());
            connection
                .execute(
                    "INSERT INTO spread_shifts(path, anchor_ref) VALUES (?1, ?2)",
                    rusqlite::params![key, serde_json::to_string(&reference).unwrap()],
                )
                .unwrap();
            return;
        }
        connection
            .execute(
                &format!(
                    "INSERT INTO {} ({}) VALUES (?1)",
                    descriptor.table, descriptor.column
                ),
                [key],
            )
            .unwrap();
    }

    #[test]
    fn folder_order_rows_are_excluded_from_orphan_scan_and_delete() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        std::fs::create_dir(&data).unwrap();
        let books = temp.path().join("books");
        let missing = temp.path().join("missing.jpg");
        let key = crate::path_key::normalize_keep_drive(&missing);
        let indices = [
            descriptor_index("folder_order.db", "folder_order_items"),
            descriptor_index("folder_order.db", "folder_order_folders"),
        ];
        let mut forged = ScanReport::default();
        for index in indices {
            insert_key(&data, index, &key);
            forged.candidates.push(CleanupCandidate {
                descriptor_index: index,
                key: key.clone(),
                physical_path: missing.clone(),
                rows: 1,
                store: "手動の並び順".into(),
                classification: PathClassification::Orphan,
            });
        }
        let cancel = AtomicBool::new(false);
        let scan = run_scan_at(&data, &books, &cancel, &progress(PHASE_SCANNING)).unwrap();
        assert!(scan.errors.is_empty(), "{:?}", scan.errors);
        assert_eq!(scan.scanned_rows, 0);
        assert!(scan.candidates.is_empty());
        let deleted = run_delete_at(&data, &books, &forged, &cancel, &progress(PHASE_DELETING));
        assert!(deleted.errors.is_empty(), "{:?}", deleted.errors);
        assert_eq!(deleted.deleted_total(), 0);
        for index in indices {
            let descriptor = &STORES[index];
            let connection = create_table(&data, descriptor);
            let count: usize = connection
                .query_row(
                    &format!("SELECT COUNT(*) FROM {}", descriptor.table),
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(count, 1);
        }
    }

    #[test]
    fn folder_order_orphan_scan_and_delete_do_not_open_database() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("folder_order.db");
        let bytes = b"unreadable folder order database";
        std::fs::write(&path, bytes).unwrap();
        let books = temp.path().join("books");
        let cancel = AtomicBool::new(false);
        let scan = run_scan_at(temp.path(), &books, &cancel, &progress(PHASE_SCANNING)).unwrap();
        assert!(scan.errors.is_empty(), "{:?}", scan.errors);
        let forged = ScanReport {
            candidates: ["folder_order_items", "folder_order_folders"]
                .into_iter()
                .map(|table| CleanupCandidate {
                    descriptor_index: descriptor_index("folder_order.db", table),
                    key: "c:/missing.jpg".into(),
                    physical_path: PathBuf::from("C:/missing.jpg"),
                    rows: 1,
                    store: "手動の並び順".into(),
                    classification: PathClassification::Orphan,
                })
                .collect(),
            ..ScanReport::default()
        };
        let deleted = run_delete_at(
            temp.path(),
            &books,
            &forged,
            &cancel,
            &progress(PHASE_DELETING),
        );
        assert!(deleted.errors.is_empty(), "{:?}", deleted.errors);
        assert_eq!(deleted.deleted_total(), 0);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn only_missing_child_of_reachable_parent_is_orphan() {
        let temp = tempfile::tempdir().unwrap();
        let existing = temp.path().join("existing.jpg");
        std::fs::write(&existing, b"x").unwrap();
        let missing = temp.path().join("missing.jpg");
        let offline = temp.path().join("offline").join("missing.jpg");

        assert_eq!(classify_path(&existing), PathClassification::Exists);
        assert_eq!(classify_path(&missing), PathClassification::Orphan);
        assert_eq!(
            classify_path(&offline),
            PathClassification::MissingFolder {
                group: temp.path().join("offline")
            }
        );
    }

    #[test]
    fn scan_counts_orphans_and_missing_folders_and_preserves_existing_rows() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let files = temp.path().join("files");
        std::fs::create_dir(&data_dir).unwrap();
        std::fs::create_dir(&files).unwrap();
        let existing = files.join("existing.jpg");
        std::fs::write(&existing, b"x").unwrap();
        let missing = files.join("missing.jpg");
        let offline = files.join("offline").join("missing.jpg");
        let rating = descriptor_index("rating.db", "ratings");
        for path in [&existing, &missing, &offline] {
            insert_key(
                &data_dir,
                rating,
                &crate::adjustment_db::normalize_path(path),
            );
        }

        let report = run_scan_at(
            &data_dir,
            Path::new(""),
            &AtomicBool::new(false),
            &progress(PHASE_SCANNING),
        )
        .unwrap();
        assert_eq!(report.orphan_total(), 1);
        assert_eq!(report.protected_total(), 0);
        assert_eq!(report.missing_folder_total(), 1);
        assert_eq!(
            report.missing_folders[0].group,
            PathBuf::from(crate::adjustment_db::normalize_path(&files.join("offline")))
        );
        assert_eq!(report.scanned_rows, 3);
    }

    #[test]
    fn folder_key_and_hash_key_are_handled_safely() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let parent = temp.path().join("folders");
        std::fs::create_dir(&data_dir).unwrap();
        std::fs::create_dir(&parent).unwrap();
        let missing_folder = parent.join("gone");
        let sidecar = descriptor_index("adjustment.db", "sidecar_sync");
        insert_key(
            &data_dir,
            sidecar,
            &crate::adjustment_db::normalize_path(&missing_folder),
        );
        std::fs::write(
            data_dir.join("pdf_passwords.json"),
            br#"{"hash1":"secret","hash2":"secret"}"#,
        )
        .unwrap();

        let report = run_scan_at(
            &data_dir,
            Path::new(""),
            &AtomicBool::new(false),
            &progress(PHASE_SCANNING),
        )
        .unwrap();
        assert_eq!(report.orphan_total(), 1);
        assert!(report.excluded.iter().any(|entry| {
            entry.store == "PDF パスワード" && entry.rows == 2 && entry.reason.contains("SHA-256")
        }));
    }

    #[test]
    fn existing_books_and_drive_stripped_rows_are_excluded_but_missing_books_are_candidates() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let books = temp.path().join("books");
        std::fs::create_dir(&data_dir).unwrap();
        std::fs::create_dir(&books).unwrap();
        let missing_page = books.join("book-a").join("gone.jpg");
        let existing_book = books.join("book-b");
        std::fs::create_dir(&existing_book).unwrap();
        let rating = descriptor_index("rating.db", "ratings");
        insert_key(
            &data_dir,
            rating,
            &crate::adjustment_db::normalize_path(&missing_page),
        );
        insert_key(
            &data_dir,
            rating,
            &crate::adjustment_db::normalize_path(&existing_book.join("gone.jpg")),
        );
        // Book-folder keys must be opt-in as well, even with the shelf present.
        insert_key(
            &data_dir,
            rating,
            &crate::adjustment_db::normalize_path(&books.join("book-a")),
        );
        let spread = descriptor_index("spread.db", "spreads");
        insert_key(&data_dir, spread, "/some/book");

        let report = run_scan_at(
            &data_dir,
            &books,
            &AtomicBool::new(false),
            &progress(PHASE_SCANNING),
        )
        .unwrap();
        assert_eq!(report.orphan_total(), 0);
        assert_eq!(report.missing_folder_total(), 2);
        assert_eq!(report.missing_folders.len(), 1);
        assert_eq!(report.missing_folders[0].rows, 2);
        assert!(
            report
                .excluded
                .iter()
                .any(|entry| entry.reason.contains("本棚配下"))
        );
        assert!(
            report
                .excluded
                .iter()
                .any(|entry| entry.store == "ページ表示モード" && entry.rows == 1)
        );
    }

    #[test]
    fn logical_shift_cleanup_counts_scopes_but_does_not_treat_missing_anchor_as_orphan() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let files = temp.path().join("books");
        std::fs::create_dir(&data_dir).unwrap();
        std::fs::create_dir(&files).unwrap();
        let existing = files.join("existing.zip");
        std::fs::write(&existing, b"fixture").unwrap();
        let missing = files.join("missing.zip");
        let index = descriptor_index("spread_shift.db", "spread_shifts");
        insert_key(
            &data_dir,
            index,
            &format!(
                "{}/chapter",
                crate::path_key::normalize_keep_drive(&existing)
            ),
        );
        insert_key(
            &data_dir,
            index,
            &format!(
                "{}/chapter",
                crate::path_key::normalize_keep_drive(&missing)
            ),
        );
        let scan = run_scan_at(
            &data_dir,
            Path::new(""),
            &AtomicBool::new(false),
            &progress(PHASE_SCANNING),
        )
        .unwrap();
        assert_eq!(scan.scanned_rows, 2);
        assert_eq!(scan.orphan_total(), 1);
        assert_eq!(
            scan.orphan_by_store,
            vec![StoreCount {
                store: "見開きの調整".into(),
                rows: 1
            }]
        );
    }

    #[test]
    fn cleanup_refuses_shift_deletion_when_original_json_is_invalid() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let files = temp.path().join("files");
        std::fs::create_dir(&data_dir).unwrap();
        std::fs::create_dir(&files).unwrap();
        let key = crate::path_key::normalize_keep_drive(&files.join("missing.zip"));
        let index = descriptor_index("spread_shift.db", "spread_shifts");
        insert_key(&data_dir, index, &key);
        let scan = run_scan_at(
            &data_dir,
            Path::new(""),
            &AtomicBool::new(false),
            &progress(PHASE_SCANNING),
        )
        .unwrap();
        assert_eq!(scan.orphan_total(), 1);
        let connection = create_table(&data_dir, &STORES[index]);
        connection
            .execute("UPDATE spread_shifts SET anchor_ref = 'not-json'", [])
            .unwrap();
        drop(connection);
        let report = run_delete_at(
            &data_dir,
            Path::new(""),
            &scan,
            &AtomicBool::new(false),
            &progress(PHASE_DELETING),
        );
        assert!(!report.errors.is_empty());
        assert_eq!(report.deleted_total(), 0);
        let connection = rusqlite::Connection::open(data_dir.join("spread_shift.db")).unwrap();
        assert_eq!(
            connection
                .query_row("SELECT anchor_ref FROM spread_shifts", [], |row| row
                    .get::<_, String>(0))
                .unwrap(),
            "not-json"
        );
    }

    #[test]
    fn delete_removes_confirmed_orphan() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let files = temp.path().join("files");
        std::fs::create_dir(&data_dir).unwrap();
        std::fs::create_dir(&files).unwrap();
        let rating = descriptor_index("rating.db", "ratings");
        insert_key(
            &data_dir,
            rating,
            &crate::adjustment_db::normalize_path(&files.join("missing.jpg")),
        );
        let scan = run_scan_at(
            &data_dir,
            Path::new(""),
            &AtomicBool::new(false),
            &progress(PHASE_SCANNING),
        )
        .unwrap();
        let report = run_delete_at(
            &data_dir,
            Path::new(""),
            &scan,
            &AtomicBool::new(false),
            &progress(PHASE_DELETING),
        );
        assert_eq!(report.deleted_total(), 1);
        let connection = create_table(&data_dir, &STORES[rating]);
        let count: i64 = connection
            .query_row("SELECT COUNT(*) FROM ratings", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn missing_folder_cleanup_is_opt_in_and_skipped_candidates_do_not_begin_epochs() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("gone/page.jpg");
        let index = descriptor_index("adjustment.db", "page_params");
        insert_key(
            temp.path(),
            index,
            &crate::adjustment_db::normalize_path(&path),
        );
        let cancel = AtomicBool::new(false);
        let mut scan = run_scan_at(
            temp.path(),
            Path::new(""),
            &cancel,
            &progress(PHASE_SCANNING),
        )
        .unwrap();
        assert_eq!(scan.missing_folder_total(), 1);
        assert!(!scan.include_missing_folders);
        let before = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample();
        let report = run_delete_at(
            temp.path(),
            Path::new(""),
            &scan,
            &cancel,
            &progress(PHASE_DELETING),
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.deleted_total(), 0);
        assert!(crate::page_edit_write_epoch::PAGE_EDIT_WRITES.accepts(before));
        scan.include_missing_folders = true;
        assert_eq!(scan.selected_total(), 1);
        assert_eq!(scan.candidate_keys().count(), 1);
        let report = run_delete_at(
            temp.path(),
            Path::new(""),
            &scan,
            &cancel,
            &progress(PHASE_DELETING),
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.deleted_total(), 1);
        assert!(report.deleted_orphan_paths.is_empty());
        let count: usize = create_table(temp.path(), &STORES[index])
            .query_row("SELECT COUNT(*) FROM page_params", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn delete_rechecks_missing_folder_group_and_restored_or_unreachable_paths_without_cache() {
        let temp = tempfile::tempdir().unwrap();
        let index = descriptor_index("rating.db", "ratings");
        let gone = temp.path().join("gone");
        let paths = [gone.join("a.jpg"), gone.join("b.jpg")];
        for path in &paths {
            insert_key(
                temp.path(),
                index,
                &crate::adjustment_db::normalize_path(path),
            );
        }
        let cancel = AtomicBool::new(false);
        let mut scan = run_scan_at(
            temp.path(),
            Path::new(""),
            &cancel,
            &progress(PHASE_SCANNING),
        )
        .unwrap();
        scan.include_missing_folders = true;
        // The same parent must be probed for each candidate when offline after scanning.
        let mut probe = ProbeFixture::default();
        probe.directory(temp.path());
        probe.links.insert(
            ProbeFixture::key(&gone),
            Err(std::io::ErrorKind::PermissionDenied),
        );
        let report = run_delete_with_probe(
            temp.path(),
            Path::new(""),
            &scan,
            &cancel,
            &progress(PHASE_DELETING),
            || {},
            Box::new(probe.clone()),
        );
        assert_eq!(report.deleted_total(), 0);
        assert_eq!(
            report
                .protected_after_scan
                .iter()
                .map(|row| row.rows)
                .sum::<usize>(),
            2
        );
        assert_eq!(probe.calls(&gone, false), 2);
        // A different highest missing folder is also a changed classification.
        let mut changed_group = ProbeFixture::default();
        changed_group.directory(temp.path().parent().unwrap());
        let report = run_delete_with_probe(
            temp.path(),
            Path::new(""),
            &scan,
            &cancel,
            &progress(PHASE_DELETING),
            || {},
            Box::new(changed_group),
        );
        assert_eq!(report.deleted_total(), 0);
        assert_eq!(
            report
                .protected_after_scan
                .iter()
                .map(|row| row.rows)
                .sum::<usize>(),
            2
        );

        // Restoring just the folder changes MissingFolder to Orphan and protects both rows.
        std::fs::create_dir(&gone).unwrap();
        let report = run_delete_at(
            temp.path(),
            Path::new(""),
            &scan,
            &cancel,
            &progress(PHASE_DELETING),
        );
        assert_eq!(report.deleted_total(), 0);
        assert_eq!(
            report
                .protected_after_scan
                .iter()
                .map(|row| row.rows)
                .sum::<usize>(),
            2
        );
        let orphan_scan = run_scan_at(
            temp.path(),
            Path::new(""),
            &cancel,
            &progress(PHASE_SCANNING),
        )
        .unwrap();
        std::fs::write(&paths[0], b"restored").unwrap();
        let report = run_delete_at(
            temp.path(),
            Path::new(""),
            &orphan_scan,
            &cancel,
            &progress(PHASE_DELETING),
        );
        assert_eq!(report.deleted_total(), 1);
        assert_eq!(
            report
                .protected_after_scan
                .iter()
                .map(|row| row.rows)
                .sum::<usize>(),
            1
        );
    }

    #[test]
    fn deletion_does_not_reuse_parent_cache_after_first_candidate() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("files");
        std::fs::create_dir(&folder).unwrap();
        let index = descriptor_index("rating.db", "ratings");
        for name in ["a.jpg", "b.jpg"] {
            insert_key(
                temp.path(),
                index,
                &crate::adjustment_db::normalize_path(&folder.join(name)),
            );
        }
        let cancel = AtomicBool::new(false);
        let scan = run_scan_at(
            temp.path(),
            Path::new(""),
            &cancel,
            &progress(PHASE_SCANNING),
        )
        .unwrap();
        let mut changed = false;
        let report = run_delete_with_hook(
            temp.path(),
            Path::new(""),
            &scan,
            &cancel,
            &progress(PHASE_DELETING),
            || {
                if !changed {
                    std::fs::remove_dir(&folder).unwrap(); // Disposable, empty folder only.
                    changed = true;
                }
            },
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.deleted_total(), 1);
        assert_eq!(
            report
                .protected_after_scan
                .iter()
                .map(|row| row.rows)
                .sum::<usize>(),
            1
        );
    }

    #[test]
    fn orphan_cleanup_purges_disk_sidecar_and_reports_only_committed_paths() {
        let temp = tempfile::tempdir().unwrap();
        let gone = temp.path().join("gone.jpg");
        let kept = temp.path().join("kept.jpg");
        std::fs::write(&kept, b"existing").unwrap();
        let index = descriptor_index("rating.db", "ratings");
        for path in [&gone, &kept] {
            insert_key(
                temp.path(),
                index,
                &crate::adjustment_db::normalize_path(path),
            );
        }
        let mut sidecar = crate::sidecar::SidecarFile::new(temp.path().to_path_buf());
        sidecar.set_adjust("gone.jpg", crate::adjustment::AdjustParams::default());
        sidecar.set_adjust("kept.jpg", crate::adjustment::AdjustParams::default());
        assert!(sidecar.flush_blocking());
        let cancel = AtomicBool::new(false);
        let scan = run_scan_at(
            temp.path(),
            Path::new(""),
            &cancel,
            &progress(PHASE_SCANNING),
        )
        .unwrap();
        let report = run_delete_at(
            temp.path(),
            Path::new(""),
            &scan,
            &cancel,
            &progress(PHASE_DELETING),
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.deleted_total(), 1);
        assert_eq!(
            report.deleted_orphan_paths,
            vec![PathBuf::from(crate::adjustment_db::normalize_path(&gone))]
        );
        let loaded = crate::sidecar::SidecarFile::load(temp.path());
        assert!(!loaded.items().contains_key("gone.jpg"));
        assert!(loaded.items().contains_key("kept.jpg"));
    }

    #[test]
    fn rotation_cleanup_reports_only_committed_nonzero_deleted_keys() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let files = temp.path().join("files");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&files).unwrap();
        let rotated = files.join("rotated.jpg");
        let zero = files.join("zero.jpg");
        let restored = files.join("restored.jpg");
        let keys =
            [&rotated, &zero, &restored].map(|path| crate::adjustment_db::normalize_path(path));
        crate::rotation_db::RotationDb::open_at(&data_dir.join("rotation.db")).unwrap();
        let connection = rusqlite::Connection::open(data_dir.join("rotation.db")).unwrap();
        for (key, angle) in keys.iter().zip([90, 0, 270]) {
            connection
                .execute(
                    "INSERT INTO rotations(path, angle) VALUES (?1, ?2)",
                    rusqlite::params![key, angle],
                )
                .unwrap();
        }
        let cancel = AtomicBool::new(false);
        let scan =
            run_scan_at(&data_dir, Path::new(""), &cancel, &progress(PHASE_SCANNING)).unwrap();
        assert!(scan.errors.is_empty(), "{:?}", scan.errors);
        assert_eq!(scan.orphan_total(), 3);
        std::fs::write(&restored, b"restored after scan").unwrap();
        let report = run_delete_at(
            &data_dir,
            Path::new(""),
            &scan,
            &cancel,
            &progress(PHASE_DELETING),
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.deleted_total(), 2);
        assert_eq!(
            report.store_mutations.rotation_keys(),
            &std::collections::BTreeSet::from([keys[0].clone()])
        );
        assert!(!report.store_mutations.caption_display_stale());
        assert_eq!(
            connection
                .query_row(
                    "SELECT angle FROM rotations WHERE path = ?1",
                    [&keys[2]],
                    |row| row.get::<_, i32>(0),
                )
                .unwrap(),
            270
        );
    }

    #[test]
    fn rotation_cleanup_cancellation_rolls_back_without_publishing_keys() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let files = temp.path().join("files");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&files).unwrap();
        let db = crate::rotation_db::RotationDb::open_at(&data_dir.join("rotation.db")).unwrap();
        for name in ["a.jpg", "b.jpg"] {
            db.set(&files.join(name), crate::rotation_db::Rotation::Cw90)
                .unwrap();
        }
        let cancel = AtomicBool::new(false);
        let scan =
            run_scan_at(&data_dir, Path::new(""), &cancel, &progress(PHASE_SCANNING)).unwrap();
        let report = run_delete_with_hook(
            &data_dir,
            Path::new(""),
            &scan,
            &cancel,
            &progress(PHASE_DELETING),
            || cancel.store(true, Ordering::Relaxed),
        );
        assert!(report.canceled);
        assert_eq!(report.deleted_total(), 0);
        assert!(report.store_mutations.rotation_keys().is_empty());
        for name in ["a.jpg", "b.jpg"] {
            assert_eq!(
                db.get(&files.join(name)),
                Some(crate::rotation_db::Rotation::Cw90)
            );
        }
    }

    #[test]
    fn cancellation_mid_descriptor_rolls_back_transaction() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let files = temp.path().join("files");
        std::fs::create_dir(&data_dir).unwrap();
        std::fs::create_dir(&files).unwrap();
        let rating = descriptor_index("rating.db", "ratings");
        for name in ["a.jpg", "b.jpg"] {
            insert_key(
                &data_dir,
                rating,
                &crate::adjustment_db::normalize_path(&files.join(name)),
            );
        }
        let scan = run_scan_at(
            &data_dir,
            Path::new(""),
            &AtomicBool::new(false),
            &progress(PHASE_SCANNING),
        )
        .unwrap();
        let cancel = AtomicBool::new(false);
        let mut seen = 0usize;
        let report = run_delete_with_hook(
            &data_dir,
            Path::new(""),
            &scan,
            &cancel,
            &progress(PHASE_DELETING),
            || {
                seen += 1;
                if seen == 1 {
                    cancel.store(true, Ordering::Relaxed);
                }
            },
        );
        assert!(report.canceled);
        let connection = create_table(&data_dir, &STORES[rating]);
        let count: i64 = connection
            .query_row("SELECT COUNT(*) FROM ratings", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 2);
    }

    #[test]
    fn delete_purge_retry_invalidates_only_confirmed_orphan_xmp_tickets() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let files = temp.path().join("files");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&files).unwrap();
        let root = files.join("gone");
        let kept = files.join("kept.png");
        std::fs::write(&kept, b"present").unwrap();
        let keys = [
            root.clone(),
            root.join("page.png"),
            PathBuf::from(format!("{}::page.png", root.display())),
            files.join("gone-other.png"),
            kept.clone(),
        ];
        let mut hydration = crate::tag_prewarm::XmpRatingHydration::default();
        let tickets = keys
            .iter()
            .map(|path| {
                let key = crate::adjustment_db::normalize_path(path);
                hydration.read_ticket(&key)
            })
            .collect::<Vec<_>>();
        let snapshot = hydration.pending_tickets();
        let empty = retry_delete_purge_journal_at(&data, &snapshot);
        assert_eq!(empty.attempted, 0);
        assert!(tickets.iter().all(|ticket| !ticket.load(Ordering::Acquire)));
        assert!(journal_failed_delete_purge(
            &data,
            &[root.clone(), kept],
            &[]
        ));
        let report = retry_delete_purge_journal_at(&data, &snapshot);
        assert_eq!(report.removed_paths, vec![root]);
        assert_eq!(report.purged, 1);
        for (index, ticket) in tickets.iter().enumerate() {
            assert_eq!(ticket.load(Ordering::Acquire), index < 3);
        }
    }

    #[test]
    fn delete_purge_journal_retries_confirmed_orphan_and_clears_itself() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let files = temp.path().join("files");
        std::fs::create_dir(&data_dir).unwrap();
        std::fs::create_dir(&files).unwrap();
        let removed = files.join("gone.jpg");
        let key = crate::adjustment_db::normalize_path(&removed);
        let rating = crate::rating_db::RatingDb::open_at(data_dir.join("rating.db")).unwrap();
        rating.set(&key, 5).unwrap();

        assert!(journal_failed_delete_purge(
            &data_dir,
            std::slice::from_ref(&removed),
            &[],
        ));
        assert!(data_dir.join(DELETE_PURGE_JOURNAL_FILE).exists());
        assert_eq!(
            rating.get(&key),
            5,
            "journal enqueue itself must not mutate DB"
        );

        let report = retry_delete_purge_journal_at(&data_dir, &Vec::new());
        assert_eq!(report.attempted, 1);
        assert_eq!(report.purged, 1);
        assert_eq!(report.removed_paths, vec![removed.clone()]);
        assert_eq!(report.remaining, 0);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(rating.get(&key), 0);
        assert!(!data_dir.join(DELETE_PURGE_JOURNAL_FILE).exists());
    }

    #[test]
    fn restored_delete_purge_journal_conservatively_covers_epub_descendants() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let files = temp.path().join("files");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&files).unwrap();
        let removed_file = files.join("gone.png");
        let db = crate::content_identity::open_ledger_connection_at(
            &data_dir.join("content_identity.db"),
        )
        .unwrap();
        drop(db);
        assert!(journal_failed_delete_purge(
            &data_dir,
            std::slice::from_ref(&removed_file),
            &[],
        ));
        assert_eq!(
            load_delete_purge_journal_unlocked(&data_dir).unwrap().len(),
            1
        );

        let (ready_tx, ready_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let covered_book = removed_file.join("child.epub");
        let holder = std::thread::spawn(move || {
            crate::pdf_loader::with_epub_pin_guard(&covered_book, || {
                ready_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            });
        });
        ready_rx.recv().unwrap();
        let retry_data = data_dir.clone();
        let (done_tx, done_rx) = mpsc::channel();
        let retry = std::thread::spawn(move || {
            done_tx
                .send(retry_delete_purge_journal_at(&retry_data, &Vec::new()))
                .unwrap();
        });
        let early_report = done_rx
            .recv_timeout(std::time::Duration::from_millis(200))
            .ok();
        release_tx.send(()).unwrap();
        let finished_early = early_report.is_some();
        let report = early_report.unwrap_or_else(|| {
            done_rx
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap()
        });
        holder.join().unwrap();
        retry.join().unwrap();
        assert!(!finished_early, "unknown restored scope must wait as Tree");
        assert_eq!(report.purged, 1);
        assert_eq!(report.remaining, 0);
    }
    #[test]
    fn composition_cleanup_uses_production_schema_and_changed_effect() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        let book = temp.path().join("missing.pdf");
        let key = crate::path_key::normalize_keep_drive(&book);
        let index = descriptor_index("book_composition.db", "book_compositions");
        insert_key(&data, index, &key);
        let cancel = AtomicBool::new(false);
        let scan = run_scan_at(&data, Path::new(""), &cancel, &progress(PHASE_SCANNING)).unwrap();
        assert!(scan.errors.is_empty(), "{:?}", scan.errors);
        assert_eq!(scan.candidates.len(), 1);
        let report = run_delete_at(
            &data,
            Path::new(""),
            &scan,
            &cancel,
            &progress(PHASE_DELETING),
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(report.store_mutations.book_composition_changed());
        let connection = create_table(&data, &STORES[index]);
        assert!(
            crate::book_composition::store::load_rows(&connection)
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    fn book_page_origin_orphan_cleanup_preserves_other_pages_and_origin_values() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        crate::book_page_origin::initialize_database_at(&data.join("book_page_origin.db")).unwrap();
        let absent = tmp.path().join("missing-page.png");
        let present = tmp.path().join("present-page.png");
        std::fs::write(&present, b"page bytes").unwrap();
        let absent_key = crate::adjustment_db::normalize_path(&absent);
        let present_key = crate::adjustment_db::normalize_path(&present);
        let conn = rusqlite::Connection::open(data.join("book_page_origin.db")).unwrap();
        for key in [&absent_key, &present_key] {
            conn.execute("INSERT INTO book_page_origins VALUES (?1, 'c:/missing-original.zip', 'archive_entry', 'chapter/page.png')", [key]).unwrap();
        }
        let cancel = AtomicBool::new(false);
        let scan = run_scan_at(&data, Path::new(""), &cancel, &progress(PHASE_SCANNING)).unwrap();
        assert!(scan.errors.is_empty(), "{:?}", scan.errors);
        assert_eq!(scan.scanned_rows, 2);
        assert_eq!(scan.orphan_total(), 1);
        assert_eq!(scan.candidates[0].key, absent_key);
        assert_eq!(scan.candidates[0].store, "本のページの元の場所");
        let report = run_delete_at(
            &data,
            Path::new(""),
            &scan,
            &cancel,
            &progress(PHASE_DELETING),
        );
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.deleted_total(), 1);
        let rows: Vec<(String, String, String, String)> = conn
            .prepare(
                "SELECT page_key, container, kind, page FROM book_page_origins ORDER BY page_key",
            )
            .unwrap()
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            rows,
            vec![(
                present_key,
                "c:/missing-original.zip".into(),
                "archive_entry".into(),
                "chapter/page.png".into()
            )]
        );
    }

    #[test]
    fn loop_animation_orphan_cleanup_removes_draft_and_recipe_and_marks_output_index() {
        use crate::loop_anim::store;
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let absent = tmp.path().join("absent.png");
        let doc = store::test_doc(&absent);
        let key = crate::adjustment_db::normalize_path(&absent);
        store::save_draft(&data, &key, &doc).unwrap();
        store::save_recipe(&data, &absent, &store::test_recipe(doc.clone())).unwrap();
        let cancel = AtomicBool::new(false);
        let books = tmp.path().join("Books");
        let scan = run_scan_at(&data, &books, &cancel, &progress(PHASE_SCANNING)).unwrap();
        assert!(scan.errors.is_empty(), "{:?}", scan.errors);
        assert_eq!(scan.orphan_total(), 2);
        let report = run_delete_at(&data, &books, &scan, &cancel, &progress(PHASE_DELETING));
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.deleted_total(), 2);
        assert!(report.store_mutations.loop_anim_index_stale());
        assert!(
            store::read_draft(&data, &key, doc.source)
                .unwrap()
                .is_none()
        );
        assert!(store::read_recipe(&data, &absent).unwrap().is_none());
    }
}
