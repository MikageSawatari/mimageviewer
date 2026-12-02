//! 明示操作による孤児メタデータ整理。
//!
//! `rename_key_migration::STORES` の `orphan_cleanup` 宣言から対象ストアを列挙し、
//! 「実体は存在しないが、その直上の親ディレクトリには到達できる」行だけを候補にする。
//! 外付けドライブ / NAS がオフライン、権限エラー、判定不能なキーは常に残す。

use std::collections::BTreeMap;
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
}

#[derive(Clone, Debug, Default)]
pub struct ScanReport {
    pub orphan_by_store: Vec<StoreCount>,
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
            .map(|candidate| candidate.key.as_str())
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
    spawn_scan_impl(data_dir, books_root)
}

fn spawn_scan_impl(data_dir: PathBuf, books_root: PathBuf) -> CleanupPending {
    let cancel = Arc::new(AtomicBool::new(false));
    let progress = Arc::new(CleanupProgress::new(PHASE_SCANNING));
    let (tx, rx) = mpsc::channel();
    let worker_cancel = Arc::clone(&cancel);
    let worker_progress = Arc::clone(&progress);
    spawn_scan_thread(data_dir, books_root, worker_cancel, worker_progress, tx);
    CleanupPending {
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
) {
    let fallback_tx = tx.clone();
    let result = std::thread::Builder::new()
        .name("metadata-cleanup-scan".into())
        .spawn(move || scan_worker(data_dir, books_root, cancel, progress, tx));
    finish_scan_spawn(result, fallback_tx);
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
) {
    let started = std::time::Instant::now();
    let result = run_scan_at(&data_dir, &books_root, &cancel, &progress);
    crate::perf::emit_ms("metadata_cleanup", "scan", 0, started);
    let message = result.map_or(WorkerResult::ScanCanceled, WorkerResult::Scan);
    let _ = tx.send(message);
}

pub fn spawn_delete(data_dir: PathBuf, books_root: PathBuf, scan: ScanReport) -> CleanupPending {
    let cancel = Arc::new(AtomicBool::new(false));
    let progress = Arc::new(CleanupProgress::new(PHASE_DELETING));
    progress.total.store(scan.orphan_total(), Ordering::Relaxed);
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
    let result = std::thread::Builder::new()
        .name("metadata-cleanup-delete".into())
        .spawn(move || delete_worker(data_dir, books_root, scan, cancel, progress, tx));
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
    if is_under_bookshelf(&path, books_root) {
        state.exclude(&store, "製本用の本棚配下は誤削除防止のため対象外", rows);
        return;
    }
    match classify_path(&path) {
        PathClassification::Exists => {}
        PathClassification::Protected => {
            *state.protected.entry(store).or_default() += rows;
        }
        PathClassification::Orphan => {
            *state.orphan.entry(store.clone()).or_default() += rows;
            state.report.candidates.push(CleanupCandidate {
                descriptor_index: index,
                key,
                physical_path: path,
                rows,
                store,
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
    mut after_candidate: F,
) -> DeleteReport
where
    F: FnMut(),
{
    let mut report = DeleteReport::default();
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
        .candidates
        .iter()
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
    let rating_write = scan
        .candidates
        .iter()
        .filter_map(|candidate| STORES.get(candidate.descriptor_index))
        .any(|descriptor| descriptor.file == "rating.db")
        .then(|| crate::rating_db::RATING_WRITES.begin());
    let tag_write = scan
        .candidates
        .iter()
        .filter_map(|candidate| STORES.get(candidate.descriptor_index))
        .any(|descriptor| {
            descriptor
                .tag_write_epoch()
                .is_some_and(|epoch| std::ptr::eq(epoch, &crate::tags_db::TAG_WRITES))
        })
        .then(|| crate::tags_db::TAG_WRITES.begin());
    let auto_tag_write = scan
        .candidates
        .iter()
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
            .candidates
            .iter()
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
    drop(rating_write);
    drop(tag_write);
    drop(auto_tag_write);
    drop(page_edit_write);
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
    let mut committed = Vec::<(String, usize, String)>::new();
    let mut protected_rows = 0usize;
    let mut failed = false;
    for candidate in candidates {
        if cancel.load(Ordering::Relaxed) {
            report.canceled = true;
            break;
        }
        if is_under_bookshelf(&candidate.physical_path, books_root)
            || classify_path(&candidate.physical_path) != PathClassification::Orphan
        {
            protected_rows += candidate.rows;
        } else {
            match transaction.execute(&sql, [&candidate.key]) {
                Ok(rows) if rows > 0 => {
                    committed.push((candidate.key.clone(), rows, candidate.store.clone()))
                }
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
        .record_rows_changed(descriptor, committed.iter().map(|(_, rows, _)| *rows).sum());
    report.store_mutations.record_rotation_keys(rotation_keys);
    for (key, rows, store) in committed {
        *deleted.entry(store).or_default() += rows;
        report.deleted_keys.push(key);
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
    match descriptor.file {
        "book_composition.db" => "本の構成",
        "rating.db" => "レーティング",
        "adjustment.db" => "補正",
        "mask.db" => "消しゴム",
        "conceal.db" => "隠蔽加工",
        "local_adjust.db" => "部分補正",
        "comic.db" => "テキスト注釈",
        "export_crop.db" => "書き出し範囲",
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
        _ => descriptor.file,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PathClassification {
    Exists,
    Orphan,
    Protected,
}

fn classify_path(path: &Path) -> PathClassification {
    if !path.is_absolute() {
        return PathClassification::Protected;
    }
    match path.try_exists() {
        Ok(true) => PathClassification::Exists,
        Ok(false) if path.parent().is_some_and(Path::is_dir) => PathClassification::Orphan,
        Ok(false) | Err(_) => PathClassification::Protected,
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
                store: "tags.db".into(),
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
                store: "folder_order.db".into(),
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
                    store: "folder_order.db".into(),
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
        assert_eq!(classify_path(&offline), PathClassification::Protected);
    }

    #[test]
    fn scan_counts_orphans_and_protects_offline_and_existing_rows() {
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
        assert_eq!(report.protected_total(), 1);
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
    fn bookshelf_and_drive_stripped_rows_are_excluded() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let books = temp.path().join("books");
        std::fs::create_dir(&data_dir).unwrap();
        std::fs::create_dir(&books).unwrap();
        let missing_page = books.join("book-a").join("gone.jpg");
        let rating = descriptor_index("rating.db", "ratings");
        insert_key(
            &data_dir,
            rating,
            &crate::adjustment_db::normalize_path(&missing_page),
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
}
