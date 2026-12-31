//! ゴミ箱移動のバックグラウンドワーカー。
//!
//! ## 設計
//!
//! 別スレッドで Windows Shell の `IFileOperation` をチャンク単位で呼び、結果を
//! `DeleteMsg` として `mpsc::Receiver` 経由で UI に返す。
//!
//! - **チャンク単位で実行**: 旧 `SHFileOperationW` の複数パス一括呼び出しは一部のパス
//!   条件下で `result == 0` を返しつつ実際には削除しない症状が再現したため採用しない。
//!   Vista+ の後継 API である `IFileOperation` に対象をまとめて予約し、
//!   `PerformOperations` をチャンクごとに 1 回だけ呼ぶ。
//! - **チャンク = cancel / UI 進捗粒度**: チャンク完了ごとに `DeleteMsg::Batch` を送り、
//!   チャンク間で mIV 側キャンセルを受け付ける。Shell 側の中断はチャンク内の
//!   失敗として扱い、未処理チャンクを捨てない。
//! - **メタ purge は worker 末尾で 1 回**: 各チャンクの Shell 成功 path と削除前 PDF path
//!   を蓄積し、キャンセル時も recycle 済みの成功分だけをまとめて hard purge する。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

/// 1 回の `IFileOperation::PerformOperations` にまとめる最大件数。
/// 大きいほど Shell の固定費を畳めるが、mIV 側キャンセルはチャンク間でしか効かない。
pub(crate) const FILE_OPERATION_CHUNK_SIZE: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeleteBatching {
    ByCount,
    BySize,
}

/// viewer close 後の decoder teardown を待つための Shell 再試行上限。
const DELETE_RETRY_LIMIT: usize = 5;
const DELETE_RETRY_BACKOFF: std::time::Duration = std::time::Duration::from_millis(200);

/// ワーカーから UI への進捗通知。
#[derive(Debug)]
pub enum DeleteMsg {
    /// 1 バッチ分の結果。`succeeded` と `failed` の和は必ずバッチに含めた件数に一致する。
    /// UI はこれを集計して進捗表示を更新するだけで、items への反映は `Done` 受信後に行う。
    Batch {
        succeeded: Vec<PathBuf>,
        failed: Vec<(PathBuf, String)>,
        /// SHA-256 キーの pdf_passwords を worker 側で purge した実 PDF path。
        /// UI は disk I/O なしで in-memory store から同じ hash を除く。
        purged_pdf_password_paths: Vec<PathBuf>,
        /// 最終 purge 失敗が永続 journal に保存され、後続 retry が必要。
        purge_deferred: bool,
    },
    /// 全バッチが終わった (キャンセル含む)。`canceled` が true ならユーザーが途中で止めた。
    Done {
        canceled: bool,
        store_mutations: crate::rename_key_migration::StoreMutationEffects,
    },
    /// Same terminal, with the Stack survivor projection prepared by this worker.
    DoneWithStack {
        canceled: bool,
        store_mutations: crate::rename_key_migration::StoreMutationEffects,
        projection: Box<crate::filename_stack_ui::StackDeletionPrepared>,
    },
}

/// UI スレッドが保持する worker ハンドル。
pub struct DeletePending {
    pub cancel: Arc<AtomicBool>,
    pub rx: mpsc::Receiver<DeleteMsg>,
    /// 削除要求を出した時点の総件数。進捗表示の分母。
    pub total: usize,
    /// これまでに成功扱いになったパス (items から抜く対象)。
    pub succeeded: Vec<PathBuf>,
    /// これまでに失敗したパスとエラーメッセージ (トースト / ログ通知用)。
    pub failed: Vec<(PathBuf, String)>,
    pub purged_pdf_password_paths: Vec<PathBuf>,
    pub purge_deferred: bool,
    /// Captured from the typed GridItem before deletion starts; never inferred from a path after
    /// the filesystem operation has removed it.
    pub source_scopes: Vec<DeleteSourceScope>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeleteSourceScope {
    Exact(PathBuf),
    Tree(PathBuf),
}

impl DeletePending {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// 処理済み件数 (成功 + 失敗)。進捗バーの分子。
    pub fn processed(&self) -> usize {
        self.succeeded.len() + self.failed.len()
    }
}

/// 削除ワーカーを spawn する。`paths` のファイル / フォルダをゴミ箱に移動し、進捗を返す。
pub fn spawn(
    paths: Vec<PathBuf>,
    source_scopes: Vec<DeleteSourceScope>,
    hwnd: Option<isize>,
) -> DeletePending {
    spawn_with_stack(paths, source_scopes, hwnd, None)
}

pub(crate) fn spawn_with_stack(
    paths: Vec<PathBuf>,
    source_scopes: Vec<DeleteSourceScope>,
    hwnd: Option<isize>,
    stack: Option<crate::filename_stack_ui::StackDeletionSource>,
) -> DeletePending {
    spawn_with_stack_and_activity(
        paths,
        source_scopes,
        hwnd,
        stack,
        DeleteBatching::ByCount,
        None,
    )
}
pub(crate) fn spawn_with_stack_and_activity(
    paths: Vec<PathBuf>,
    source_scopes: Vec<DeleteSourceScope>,
    hwnd: Option<isize>,
    stack: Option<crate::filename_stack_ui::StackDeletionSource>,
    batching: DeleteBatching,
    activity: Option<crate::idle_prepare::owner::IdleActivity>,
) -> DeletePending {
    let total = paths.len();
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let paths_for_error = paths.clone();

    let cancel_worker = Arc::clone(&cancel);
    let tx_worker = tx.clone();
    let worker_scopes = source_scopes.clone();
    let spawn_result = std::thread::Builder::new()
        .name("delete-worker".into())
        .spawn(move || {
            let _activity = activity;
            run_worker(
                paths,
                worker_scopes,
                hwnd.unwrap_or_default(),
                cancel_worker,
                tx_worker,
                stack,
                batching,
            );
        });
    if let Err(e) = spawn_result {
        let message = format!("削除 worker を開始できません: {e}");
        crate::logger::log(format!("[delete] worker spawn failed: {e}"));
        let failed = paths_for_error
            .into_iter()
            .map(|path| (path, message.clone()))
            .collect();
        let _ = tx.send(DeleteMsg::Batch {
            succeeded: Vec::new(),
            failed,
            purged_pdf_password_paths: Vec::new(),
            purge_deferred: false,
        });
        let _ = tx.send(DeleteMsg::Done {
            canceled: false,
            store_mutations: Default::default(),
        });
    }

    DeletePending {
        cancel,
        rx,
        total,
        succeeded: Vec::new(),
        failed: Vec::new(),
        purged_pdf_password_paths: Vec::new(),
        purge_deferred: false,
        source_scopes,
    }
}

fn run_worker(
    paths: Vec<PathBuf>,
    source_scopes: Vec<DeleteSourceScope>,
    hwnd: isize,
    cancel: Arc<AtomicBool>,
    tx: mpsc::Sender<DeleteMsg>,
    stack: Option<crate::filename_stack_ui::StackDeletionSource>,
    batching: DeleteBatching,
) {
    let data_dir = crate::data_dir::get();
    run_worker_with_metadata(
        &data_dir,
        paths,
        source_scopes,
        hwnd,
        cancel,
        tx,
        stack,
        batching,
        recycle_chunk,
    );
}

fn run_worker_with_metadata(
    data_dir: &Path,
    paths: Vec<PathBuf>,
    source_scopes: Vec<DeleteSourceScope>,
    hwnd: isize,
    cancel: Arc<AtomicBool>,
    tx: mpsc::Sender<DeleteMsg>,
    stack: Option<crate::filename_stack_ui::StackDeletionSource>,
    batching: DeleteBatching,
    recycle: impl FnMut(isize, &[PathBuf]) -> DeleteChunkOutcome,
) {
    let has_pdf_passwords = crate::pdf_passwords::PdfPasswordStore::has_entries_at(data_dir);
    let mut capacities = std::collections::HashMap::new();
    run_worker_with_recycler_scoped(
        data_dir,
        paths,
        source_scopes,
        hwnd,
        cancel,
        tx,
        has_pdf_passwords,
        stack,
        batching,
        |path| recycle_capacity_for_path(path, &mut capacities),
        measure_delete_size,
        recycle,
        collect_pdf_paths_for_delete,
        |succeeded, pdf_paths, guard| {
            crate::rename_key_migration::purge_removed_scopes_guarded_at(
                data_dir, succeeded, pdf_paths, guard,
            )
        },
        |succeeded, pdf_paths| {
            crate::metadata_cleanup::journal_failed_delete_purge(data_dir, succeeded, pdf_paths)
        },
    );
}

pub(crate) struct TreeDeleteResult {
    pub(crate) store_mutations: crate::rename_key_migration::StoreMutationEffects,
    pub(crate) purge_deferred: bool,
    pub(crate) purged_pdf_password_paths: Vec<PathBuf>,
}

/// Run a single folder deletion on the caller's worker thread, including metadata purge.
pub(crate) fn delete_tree_at(
    data_dir: &Path,
    path: &Path,
    hwnd: Option<isize>,
    recycle: impl FnMut(isize, &[PathBuf]) -> DeleteChunkOutcome,
) -> Result<TreeDeleteResult, String> {
    let (tx, rx) = mpsc::channel();
    run_worker_with_metadata(
        data_dir,
        vec![path.to_owned()],
        vec![DeleteSourceScope::Tree(path.to_owned())],
        hwnd.unwrap_or_default(),
        Arc::new(AtomicBool::new(false)),
        tx,
        None,
        DeleteBatching::ByCount,
        recycle,
    );
    let mut removed = false;
    let mut purge_deferred = false;
    let mut purged_pdf_password_paths = Vec::new();
    for message in rx {
        match message {
            DeleteMsg::Batch {
                succeeded,
                failed,
                purge_deferred: deferred,
                purged_pdf_password_paths: pdf_paths,
            } => {
                if let Some((_, reason)) = failed.into_iter().next() {
                    return Err(reason);
                }
                removed |= succeeded
                    .iter()
                    .any(|removed| crate::folder_tree::path_eq(removed, path));
                purge_deferred |= deferred;
                purged_pdf_password_paths.extend(pdf_paths);
            }
            DeleteMsg::Done {
                canceled: false,
                store_mutations,
            } if removed => {
                return Ok(TreeDeleteResult {
                    store_mutations,
                    purge_deferred,
                    purged_pdf_password_paths,
                });
            }
            _ => break,
        }
    }
    Err("削除の完了を確認できません".into())
}

fn run_worker_with_recycler_scoped<F, C, P, J>(
    data_dir: &std::path::Path,
    paths: Vec<PathBuf>,
    source_scopes: Vec<DeleteSourceScope>,
    hwnd: isize,
    cancel: Arc<AtomicBool>,
    tx: mpsc::Sender<DeleteMsg>,
    collect_pdf_paths: bool,
    stack: Option<crate::filename_stack_ui::StackDeletionSource>,
    batching: DeleteBatching,
    mut capacity: impl FnMut(&Path) -> Option<u64>,
    mut measure: impl FnMut(&Path, u64, Option<usize>, &AtomicBool) -> DeleteSize,
    mut recycle: F,
    mut collect_pdfs: C,
    mut purge: P,
    mut journal_failure: J,
) where
    F: FnMut(isize, &[PathBuf]) -> DeleteChunkOutcome,
    C: FnMut(&[PathBuf], &AtomicBool) -> Vec<PathBuf>,
    P: FnMut(
        &[DeleteSourceScope],
        &[PathBuf],
        &crate::rename_key_migration::DeleteMaintenanceLease,
    ) -> crate::rename_key_migration::PurgeReport,
    J: FnMut(&[PathBuf], &[PathBuf]) -> bool,
{
    let mut succeeded_for_purge = Vec::new();
    let mut pdf_paths_for_purge = Vec::new();
    let mut canceled = false;
    let mut receiver_open = true;

    // One owner spans every Shell chunk, including its confirmation/progress,
    // and the final purge (also after cancel or a partial Shell failure).
    let range_guard =
        match crate::rename_key_migration::acquire_delete_epub_guard(data_dir, &source_scopes) {
            Ok(guard) => guard,
            Err(error) => {
                let message = format!("削除前のメタ情報処理を開始できません: {error}");
                crate::logger::log(format!("[delete] maintenance acquisition failed: {error}"));
                let _ = tx.send(DeleteMsg::Batch {
                    succeeded: Vec::new(),
                    failed: paths
                        .into_iter()
                        .map(|path| (path, message.clone()))
                        .collect(),
                    purged_pdf_password_paths: Vec::new(),
                    purge_deferred: false,
                });
                let _ = tx.send(completed_delete(false, Default::default(), stack, &[]));
                return;
            }
        };

    let mut remaining = paths.as_slice();
    while !remaining.is_empty() {
        if cancel.load(Ordering::Relaxed) {
            canceled = true;
            break;
        }
        let count = match batching {
            DeleteBatching::ByCount => remaining.len().min(FILE_OPERATION_CHUNK_SIZE),
            DeleteBatching::BySize => {
                let Some(count) =
                    next_recycle_chunk_len(remaining, &cancel, &mut capacity, &mut measure)
                else {
                    canceled = true;
                    break;
                };
                count
            }
        };
        let (chunk, rest) = remaining.split_at(count);
        remaining = rest;

        let t0 = std::time::Instant::now();
        // pdf_passwords.json は path hash しか持たず prefix 逆引きできないため、フォルダが
        // Shell で消える前に配下 PDF path を列挙する。保存行が無い場合は走査自体を省く。
        // reparse directory は辿らない。
        let pdf_candidates = if collect_pdf_paths {
            collect_pdfs(chunk, &cancel)
        } else {
            Vec::new()
        };
        if cancel.load(Ordering::Relaxed) {
            canceled = true;
            break;
        }
        let outcome = recycle_chunk_with_retry(hwnd, chunk, &cancel, &mut recycle);
        if crate::perf::is_enabled() {
            crate::perf::event(
                "delete",
                "shell_chunk",
                Some("ifileoperation"),
                0,
                &[
                    (
                        "ms",
                        serde_json::Value::from(t0.elapsed().as_secs_f64() * 1000.0),
                    ),
                    ("count", serde_json::Value::from(chunk.len() as u64)),
                    (
                        "succeeded",
                        serde_json::Value::from(outcome.succeeded.len() as u64),
                    ),
                    (
                        "failed",
                        serde_json::Value::from(outcome.failed.len() as u64),
                    ),
                    (
                        "shell_aborted",
                        serde_json::Value::from(outcome.shell_aborted),
                    ),
                ],
            );
        }

        for (path, msg) in &outcome.failed {
            crate::logger::log(format!("[delete] failed: {}: {msg}", path.display()));
        }
        let purged_pdf_password_paths = pdf_candidates
            .into_iter()
            .filter(|path| path_matches_removed(path, &outcome.succeeded))
            .collect::<Vec<_>>();
        succeeded_for_purge.extend(outcome.succeeded.iter().cloned());
        pdf_paths_for_purge.extend(purged_pdf_password_paths.iter().cloned());
        if tx
            .send(DeleteMsg::Batch {
                succeeded: outcome.succeeded,
                failed: outcome.failed,
                purged_pdf_password_paths,
                purge_deferred: false,
            })
            .is_err()
        {
            receiver_open = false;
            break;
        }
        if cancel.load(Ordering::Relaxed) {
            canceled = true;
            break;
        }
    }
    pdf_paths_for_purge.sort();
    pdf_paths_for_purge.dedup();
    let mut purge_deferred = false;
    let mut store_mutations = crate::rename_key_migration::StoreMutationEffects::default();
    if !succeeded_for_purge.is_empty() {
        let purge_started = std::time::Instant::now();
        let mut attempts = 1usize;
        let succeeded_scopes = source_scopes
            .iter()
            .filter(|scope| {
                let scoped_path = match scope {
                    DeleteSourceScope::Exact(path) | DeleteSourceScope::Tree(path) => path,
                };
                succeeded_for_purge
                    .iter()
                    .any(|path| crate::folder_tree::path_eq(path, scoped_path))
            })
            .cloned()
            .collect::<Vec<_>>();
        let mut report = purge(&succeeded_scopes, &pdf_paths_for_purge, &range_guard);
        store_mutations.merge(report.store_mutations);
        let mut rows = report.rows;
        let mut db_open_count = report.db_open_count;
        for retry in 1..=3 {
            if report.errors.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50 * retry));
            report = purge(&succeeded_scopes, &pdf_paths_for_purge, &range_guard);
            store_mutations.merge(report.store_mutations);
            attempts += 1;
            rows += report.rows;
            db_open_count += report.db_open_count;
        }
        let purge_ms = purge_started.elapsed().as_secs_f64() * 1000.0;
        crate::logger::log(format!(
            "[delete] metadata hard purge rows={rows} removed={} errors={} attempts={attempts} db_opens={db_open_count} ms={purge_ms:.1}",
            succeeded_for_purge.len(),
            report.errors.len()
        ));
        if crate::perf::is_enabled() {
            crate::perf::event(
                "delete",
                "metadata_purge",
                Some("worker_tail"),
                0,
                &[
                    ("ms", serde_json::Value::from(purge_ms)),
                    (
                        "removed",
                        serde_json::Value::from(succeeded_for_purge.len() as u64),
                    ),
                    (
                        "pdf_paths",
                        serde_json::Value::from(pdf_paths_for_purge.len() as u64),
                    ),
                    ("attempts", serde_json::Value::from(attempts as u64)),
                    ("db_opens", serde_json::Value::from(db_open_count as u64)),
                    ("rows", serde_json::Value::from(rows as u64)),
                    (
                        "errors",
                        serde_json::Value::from(report.errors.len() as u64),
                    ),
                ],
            );
        }
        if !report.errors.is_empty() {
            purge_deferred = journal_failure(&succeeded_for_purge, &pdf_paths_for_purge);
            crate::logger::log(format!(
                "[delete] metadata hard purge deferred journaled={purge_deferred}"
            ));
        }
        for error in report.errors {
            crate::logger::log(format!("[delete] metadata hard purge failed: {error}"));
        }
    }

    if receiver_open && purge_deferred {
        receiver_open = tx
            .send(DeleteMsg::Batch {
                succeeded: Vec::new(),
                failed: Vec::new(),
                purged_pdf_password_paths: Vec::new(),
                purge_deferred: true,
            })
            .is_ok();
    }
    if receiver_open {
        // Candidate reads use the ordinary DB read boundary after deletion maintenance.
        drop(range_guard);
        let _ = tx.send(completed_delete(
            canceled || cancel.load(Ordering::Relaxed),
            store_mutations,
            stack,
            &succeeded_for_purge,
        ));
    }
}

pub(crate) fn completed_delete(
    canceled: bool,
    store_mutations: crate::rename_key_migration::StoreMutationEffects,
    stack: Option<crate::filename_stack_ui::StackDeletionSource>,
    succeeded: &[PathBuf],
) -> DeleteMsg {
    match stack.filter(|_| !succeeded.is_empty()) {
        Some(source) => DeleteMsg::DoneWithStack {
            canceled,
            store_mutations,
            projection: Box::new(source.prepare(succeeded)),
        },
        None => DeleteMsg::Done {
            canceled,
            store_mutations,
        },
    }
}

#[cfg(test)]
pub(crate) fn spawn_with_recycler_for_test<F>(
    paths: Vec<PathBuf>,
    source_scopes: Vec<DeleteSourceScope>,
    stack: Option<crate::filename_stack_ui::StackDeletionSource>,
    recycle: F,
) -> DeletePending
where
    F: FnMut(isize, &[PathBuf]) -> DeleteChunkOutcome + Send + 'static,
{
    let total = paths.len();
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_worker = Arc::clone(&cancel);
    let (tx, rx) = mpsc::channel();
    let worker_scopes = source_scopes.clone();
    std::thread::Builder::new()
        .name("delete-worker-test".into())
        .spawn(move || {
            let data_dir = crate::data_dir::get();
            run_worker_with_metadata(
                &data_dir,
                paths,
                worker_scopes,
                0,
                cancel_worker,
                tx,
                stack,
                DeleteBatching::ByCount,
                recycle,
            );
        })
        .expect("start test delete worker");
    DeletePending {
        cancel,
        rx,
        total,
        succeeded: Vec::new(),
        failed: Vec::new(),
        purged_pdf_password_paths: Vec::new(),
        purge_deferred: false,
        source_scopes,
    }
}

#[cfg(test)]
fn run_worker_with_recycler<F, C, P, J>(
    data_dir: &std::path::Path,
    paths: Vec<PathBuf>,
    hwnd: isize,
    cancel: Arc<AtomicBool>,
    tx: mpsc::Sender<DeleteMsg>,
    collect_pdf_paths: bool,
    recycle: F,
    collect_pdfs: C,
    mut purge: P,
    journal_failure: J,
) where
    F: FnMut(isize, &[PathBuf]) -> DeleteChunkOutcome,
    C: FnMut(&[PathBuf], &AtomicBool) -> Vec<PathBuf>,
    P: FnMut(
        &[PathBuf],
        &[PathBuf],
        &crate::rename_key_migration::DeleteMaintenanceLease,
    ) -> crate::rename_key_migration::PurgeReport,
    J: FnMut(&[PathBuf], &[PathBuf]) -> bool,
{
    let scopes = paths
        .iter()
        .cloned()
        .map(DeleteSourceScope::Exact)
        .collect();
    run_worker_with_recycler_scoped(
        data_dir,
        paths,
        scopes,
        hwnd,
        cancel,
        tx,
        collect_pdf_paths,
        None,
        DeleteBatching::ByCount,
        |_| None,
        measure_delete_size,
        recycle,
        collect_pdfs,
        |scopes, pdf_paths, guard| {
            let paths = scopes
                .iter()
                .map(|scope| match scope {
                    DeleteSourceScope::Exact(path) | DeleteSourceScope::Tree(path) => path.clone(),
                })
                .collect::<Vec<_>>();
            purge(&paths, pdf_paths, guard)
        },
        journal_failure,
    );
}

/// Logical bytes, with distinct early-stop and cancellation outcomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeleteSize {
    Complete(u64),
    OverBytes,
    Unknown,
    Canceled,
}

#[cfg(any(windows, test))]
pub(crate) fn delete_attributes_unavailable(attributes: u32) -> bool {
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x40000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x400000;
    attributes & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
}

pub(crate) fn delete_metadata_unavailable(metadata: &std::fs::Metadata) -> bool {
    // Windows std's is_symlink includes name-surrogate reparse points (junctions too).
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        delete_attributes_unavailable(metadata.file_attributes())
    }
    #[cfg(not(windows))]
    false
}

pub(crate) fn measure_delete_size(
    path: &Path,
    stop_bytes: u64,
    item_limit: Option<usize>,
    cancel: &AtomicBool,
) -> DeleteSize {
    let mut bytes = 0u64;
    let mut items = 0usize;
    let mut directories: Vec<std::fs::ReadDir> = Vec::new();
    let mut next = Some(path.to_owned());
    loop {
        if cancel.load(Ordering::Relaxed) {
            return DeleteSize::Canceled;
        }
        let entry = if let Some(path) = next.take() {
            std::fs::symlink_metadata(&path).map(|metadata| (path, metadata))
        } else if let Some(entries) = directories.last_mut() {
            match entries.next() {
                Some(Ok(entry)) => entry.metadata().map(|metadata| (entry.path(), metadata)),
                Some(Err(error)) => Err(error),
                None => {
                    directories.pop();
                    continue;
                }
            }
        } else {
            return DeleteSize::Complete(bytes);
        };
        let Ok((current, metadata)) = entry else {
            return DeleteSize::Unknown;
        };
        if delete_metadata_unavailable(&metadata) {
            return DeleteSize::Unknown;
        }
        items += 1;
        if item_limit.is_some_and(|limit| items >= limit) {
            return DeleteSize::Unknown;
        }
        if metadata.is_dir() {
            match std::fs::read_dir(&current) {
                Ok(entries) => directories.push(entries),
                Err(_) => return DeleteSize::Unknown,
            }
        } else if metadata.is_file() {
            bytes = bytes.saturating_add(metadata.len());
        } else {
            return DeleteSize::Unknown;
        }
        if bytes > stop_bytes {
            return DeleteSize::OverBytes;
        }
    }
}

fn recycle_capacity_for_path(
    path: &Path,
    capacities: &mut std::collections::HashMap<String, Option<u64>>,
) -> Option<u64> {
    #[cfg(all(windows, not(test)))]
    {
        use crate::ui_dialogs::context_menu::{
            windows_path_root_for_file_operation, windows_recycle_bin_max_capacity_bytes,
            windows_root_may_permanently_delete,
        };
        let root = windows_path_root_for_file_operation(path)?;
        *capacities.entry(root.clone()).or_insert_with(|| {
            if windows_root_may_permanently_delete(&root) {
                None
            } else {
                windows_recycle_bin_max_capacity_bytes(&root)
            }
        })
    }
    #[cfg(any(not(windows), test))]
    {
        let _ = (path, capacities);
        None
    }
}

const CHUNK_MEASURE_ITEM_LIMIT: usize = 10_000;

/// Form only the next Shell batch, preserving source order. A candidate which
/// does not fit is measured again after the preceding batch has been removed.
fn next_recycle_chunk_len(
    paths: &[PathBuf],
    cancel: &AtomicBool,
    capacity: &mut impl FnMut(&Path) -> Option<u64>,
    mut measure: impl FnMut(&Path, u64, Option<usize>, &AtomicBool) -> DeleteSize,
) -> Option<usize> {
    if paths.len() == 1 {
        return (!cancel.load(Ordering::Relaxed)).then_some(1);
    }
    let mut bytes = 0u64;
    let mut limit = u64::MAX;
    let mut count = 0;
    for path in paths.iter().take(FILE_OPERATION_CHUNK_SIZE) {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        if let Some(capacity) = capacity(path) {
            let next_limit = limit.min(capacity / 2);
            if bytes > next_limit {
                return Some(count.max(1));
            }
            match measure(
                path,
                next_limit - bytes,
                Some(CHUNK_MEASURE_ITEM_LIMIT),
                cancel,
            ) {
                DeleteSize::Canceled => return None,
                DeleteSize::OverBytes => return Some(count.max(1)),
                DeleteSize::Unknown => {
                    crate::logger::log(format!(
                        "[delete] size measurement unknown: {}",
                        path.display()
                    ));
                    return Some(count.max(1));
                }
                DeleteSize::Complete(size) => {
                    let total = bytes.saturating_add(size);
                    if total > next_limit {
                        return Some(count.max(1));
                    }
                    bytes = total;
                    limit = next_limit;
                }
            }
        }
        count += 1;
    }
    (!cancel.load(Ordering::Relaxed)).then_some(count)
}

fn path_matches_removed(path: &std::path::Path, removed: &[PathBuf]) -> bool {
    let key = crate::adjustment_db::normalize_path(path);
    removed.iter().any(|removed_path| {
        let removed_key = crate::adjustment_db::normalize_path(removed_path);
        key == removed_key
            || key.starts_with(&format!("{removed_key}/"))
            || key.starts_with(&format!("{removed_key}::"))
    })
}

/// pdf_passwords.json は path の SHA-256 hash しか保持しないため、フォルダ削除の prefix
/// purge に必要な PDF path を削除前に集める。I/O は delete worker 上で行い、junction / symlink
/// directory は辿らない。
fn collect_pdf_paths_for_delete(paths: &[PathBuf], cancel: &AtomicBool) -> Vec<PathBuf> {
    let mut pdfs = Vec::new();
    let mut stack = paths.to_vec();
    while let Some(path) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
        {
            pdfs.push(path.clone());
        }
        let Ok(entries) = std::fs::read_dir(&path) else {
            continue;
        };
        for entry in entries.flatten() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            match crate::fs_entry::classify_dir_entry(&entry, &file_type) {
                crate::fs_entry::DirEntryKind::Directory => stack.push(entry.path()),
                crate::fs_entry::DirEntryKind::File => {
                    let child = entry.path();
                    if child
                        .extension()
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
                    {
                        pdfs.push(child);
                    }
                }
                crate::fs_entry::DirEntryKind::ReparseDirectory
                | crate::fs_entry::DirEntryKind::Other => {}
            }
        }
    }
    pdfs.sort();
    pdfs.dedup();
    pdfs
}

pub(crate) struct DeleteChunkOutcome {
    pub(crate) succeeded: Vec<PathBuf>,
    pub(crate) failed: Vec<(PathBuf, String)>,
    pub(crate) shell_aborted: bool,
    pub(crate) retryable: bool,
}

impl DeleteChunkOutcome {
    pub(crate) fn all_failed(paths: &[PathBuf], message: String) -> Self {
        Self {
            succeeded: Vec::new(),
            failed: paths
                .iter()
                .cloned()
                .map(|path| (path, message.clone()))
                .collect(),
            shell_aborted: false,
            retryable: false,
        }
    }
}

fn recycle_chunk_with_retry<F>(
    hwnd: isize,
    paths: &[PathBuf],
    cancel: &AtomicBool,
    recycle: &mut F,
) -> DeleteChunkOutcome
where
    F: FnMut(isize, &[PathBuf]) -> DeleteChunkOutcome,
{
    let mut pending = paths.to_vec();
    let mut succeeded = Vec::new();
    for retry in 0..=DELETE_RETRY_LIMIT {
        let outcome = recycle(hwnd, &pending);
        succeeded.extend(outcome.succeeded);
        if outcome.failed.is_empty() {
            return DeleteChunkOutcome {
                succeeded,
                failed: Vec::new(),
                shell_aborted: outcome.shell_aborted,
                retryable: false,
            };
        }
        if !outcome.retryable || retry == DELETE_RETRY_LIMIT || cancel.load(Ordering::Relaxed) {
            return DeleteChunkOutcome {
                succeeded,
                failed: outcome.failed,
                shell_aborted: outcome.shell_aborted,
                retryable: outcome.retryable,
            };
        }
        if wait_retry_backoff(cancel) {
            return DeleteChunkOutcome {
                succeeded,
                failed: outcome.failed,
                shell_aborted: outcome.shell_aborted,
                retryable: true,
            };
        }
        // 成功済み項目は再投入せず、残った失敗項目だけを新しい IFileOperation で試す。
        pending = outcome.failed.into_iter().map(|(path, _)| path).collect();
    }
    unreachable!()
}

fn wait_retry_backoff(cancel: &AtomicBool) -> bool {
    let deadline = std::time::Instant::now() + DELETE_RETRY_BACKOFF;
    while std::time::Instant::now() < deadline {
        if cancel.load(Ordering::Relaxed) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    cancel.load(Ordering::Relaxed)
}

fn is_retryable_shell_failure(shell_aborted: bool, hresult: Option<i32>) -> bool {
    if hresult.is_some_and(crate::shell_file_ops::is_cancel_hresult) {
        return false;
    }
    const WIN32_SHARING: i32 = 0x8007_0020_u32 as i32;
    const WIN32_LOCK: i32 = 0x8007_0021_u32 as i32;
    const COPYENGINE_SHARING_SRC: i32 = 0x8027_0027_u32 as i32;
    const COPYENGINE_SHARING_DEST: i32 = 0x8027_0028_u32 as i32;
    shell_aborted
        || matches!(
            hresult,
            Some(WIN32_SHARING | WIN32_LOCK | COPYENGINE_SHARING_SRC | COPYENGINE_SHARING_DEST)
        )
}

/// `IFileOperation` (削除) のフラグ。**FOF_WANTNUKEWARNING を必ず含める**こと。
/// 容量超過の対象では Windows の完全削除警告が出る。ゴミ箱無効のドライブや
/// ネットワークでは警告なしで完全削除されるため、mIV の確認が先に伝える。
#[cfg(windows)]
fn recycle_flags() -> windows::Win32::UI::Shell::FILEOPERATION_FLAGS {
    use windows::Win32::UI::Shell::{
        FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
        FOFX_ADDUNDORECORD, FOFX_RECYCLEONDELETE,
    };
    FOF_ALLOWUNDO
        | FOFX_RECYCLEONDELETE
        | FOFX_ADDUNDORECORD
        | FOF_WANTNUKEWARNING
        | FOF_NOCONFIRMATION
        | FOF_NOERRORUI
        | FOF_SILENT
}

/// 複数パス (ファイルまたはフォルダ) を 1 回の `IFileOperation` で削除する。
#[cfg(windows)]
fn recycle_chunk(hwnd: isize, paths: &[PathBuf]) -> DeleteChunkOutcome {
    // If any test breaks a deletion-refusal boundary, the production recycler
    // must still refuse Shell operations. Only explicit ignored probes bypass it.
    if cfg!(test) {
        return DeleteChunkOutcome::all_failed(paths, "Shell recycle is disabled in tests".into());
    }
    recycle_chunk_with_policy(hwnd, paths, false)
}

#[cfg(all(test, windows))]
fn recycle_chunk_real_for_ignored_test(hwnd: isize, paths: &[PathBuf]) -> DeleteChunkOutcome {
    recycle_chunk_with_policy(hwnd, paths, false)
}

/// Production recycler for book deletion, which may use the Shell's permanent deletion warning.
pub(crate) fn recycle_book_tree(hwnd: isize, paths: &[PathBuf]) -> DeleteChunkOutcome {
    recycle_chunk(hwnd, paths)
}

/// Emulate a successful folder move for tests using disposable book folders.
#[cfg(test)]
pub(crate) fn recycle_tree_for_test(_hwnd: isize, paths: &[PathBuf]) -> DeleteChunkOutcome {
    assert_eq!(paths.len(), 1);
    let temp = std::env::temp_dir();
    assert!(paths[0].starts_with(&temp) && paths[0] != temp);
    assert!(
        !paths[0]
            .components()
            .any(|part| part == std::path::Component::ParentDir)
    );
    std::fs::remove_dir_all(&paths[0]).unwrap();
    DeleteChunkOutcome {
        succeeded: paths.to_vec(),
        failed: Vec::new(),
        shell_aborted: false,
        retryable: false,
    }
}

/// Append Undo must have an actual recycle item for each exact source. It never
/// infers success from disappearance and never retries or falls back to deletion.
pub(crate) fn recycle_required(hwnd: Option<isize>, paths: &[PathBuf]) -> DeleteChunkOutcome {
    if cfg!(test) {
        return DeleteChunkOutcome::all_failed(paths, "Shell recycle is disabled in tests".into());
    }
    let mut result = DeleteChunkOutcome {
        succeeded: Vec::new(),
        failed: Vec::new(),
        shell_aborted: false,
        retryable: false,
    };
    for chunk in paths.chunks(FILE_OPERATION_CHUNK_SIZE) {
        #[cfg(windows)]
        let outcome = recycle_chunk_with_policy(hwnd.unwrap_or_default(), chunk, true);
        #[cfg(not(windows))]
        let outcome = recycle_chunk(hwnd.unwrap_or_default(), chunk);
        result.succeeded.extend(outcome.succeeded);
        result.failed.extend(outcome.failed);
        result.shell_aborted |= outcome.shell_aborted;
    }
    result
}

#[cfg(windows)]
fn required_recycle_flags() -> windows::Win32::UI::Shell::FILEOPERATION_FLAGS {
    use windows::Win32::UI::Shell::{
        FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOFX_EARLYFAILURE,
        FOFX_RECYCLEONDELETE,
    };
    FOF_ALLOWUNDO
        | FOF_NOCONFIRMATION
        | FOF_NOERRORUI
        | FOF_SILENT
        | FOFX_EARLYFAILURE
        | FOFX_RECYCLEONDELETE
}

fn required_recycle_callback_result(hr: i32, has_recycle_item: bool) -> Result<(), String> {
    if hr < 0 {
        Err(format!("ごみ箱への移動に失敗しました: 0x{:08x}", hr as u32))
    } else if !has_recycle_item {
        Err("ごみ箱への移動を確認できません (ごみ箱内の対象なし)".into())
    } else {
        Ok(())
    }
}

fn completed_required_recycle(result: Option<Result<(), String>>) -> Result<(), String> {
    result.unwrap_or_else(|| Err("ごみ箱への移動結果を確認できません (Shell callbackなし)".into()))
}

#[cfg(windows)]
#[windows::core::implement(windows::Win32::UI::Shell::IFileOperationProgressSink)]
struct RequiredRecycleSink {
    result: Arc<std::sync::Mutex<Option<Result<(), String>>>>,
}

#[cfg(windows)]
#[allow(non_snake_case)]
impl windows::Win32::UI::Shell::IFileOperationProgressSink_Impl for RequiredRecycleSink_Impl {
    fn StartOperations(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: windows::core::HRESULT) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreRenameItem(
        &self,
        _: u32,
        _: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows::core::PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostRenameItem(
        &self,
        _: u32,
        _: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows::core::PCWSTR,
        _: windows::core::HRESULT,
        _: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreMoveItem(
        &self,
        _: u32,
        _: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows::core::PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows::core::PCWSTR,
        _: windows::core::HRESULT,
        _: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        _: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows::core::PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows::core::PCWSTR,
        _: windows::core::HRESULT,
        _: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreDeleteItem(
        &self,
        flags: u32,
        _: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows::core::Result<()> {
        use windows::Win32::UI::Shell::TSF_DELETE_RECYCLE_IF_POSSIBLE;
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            *self.result.lock().unwrap() =
                Some(Err("ごみ箱へ移せないため完全削除を拒否しました".into()));
            return Err(windows::core::Error::from_hresult(
                windows::Win32::Foundation::E_ABORT,
            ));
        }
        Ok(())
    }
    fn PostDeleteItem(
        &self,
        _: u32,
        _: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
        hr: windows::core::HRESULT,
        recycle_item: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows::core::Result<()> {
        *self.result.lock().unwrap() = Some(required_recycle_callback_result(
            hr.0,
            recycle_item.as_ref().is_some(),
        ));
        Ok(())
    }
    fn PreNewItem(
        &self,
        _: u32,
        _: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows::core::PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows::core::PCWSTR,
        _: &windows::core::PCWSTR,
        _: u32,
        _: windows::core::HRESULT,
        _: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
}

#[cfg(windows)]
fn recycle_chunk_with_policy(
    hwnd: isize,
    paths: &[PathBuf],
    require_recycle: bool,
) -> DeleteChunkOutcome {
    use windows::Win32::Foundation::{HWND, RPC_E_CHANGED_MODE};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::UI::Shell::{
        FileOperation, IFileOperation, IFileOperationProgressSink, IShellItem,
        SHCreateItemFromParsingName,
    };
    use windows::core::{IUnknown, PCWSTR};

    struct ComStaGuard {
        uninitialize: bool,
    }

    impl ComStaGuard {
        fn new() -> Result<Self, String> {
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            if hr.is_ok() {
                Ok(Self { uninitialize: true })
            } else if hr == RPC_E_CHANGED_MODE {
                Ok(Self {
                    uninitialize: false,
                })
            } else {
                Err(format!("CoInitializeEx(STA) failed: 0x{:08x}", hr.0))
            }
        }
    }

    impl Drop for ComStaGuard {
        fn drop(&mut self) {
            if self.uninitialize {
                unsafe { CoUninitialize() };
            }
        }
    }

    let _com = match ComStaGuard::new() {
        Ok(guard) => guard,
        Err(err) => return DeleteChunkOutcome::all_failed(paths, err),
    };
    let op: IFileOperation = match unsafe {
        CoCreateInstance(&FileOperation, None::<&IUnknown>, CLSCTX_INPROC_SERVER)
    } {
        Ok(op) => op,
        Err(e) => {
            return DeleteChunkOutcome::all_failed(
                paths,
                format!("IFileOperation を作成できません: {e}"),
            );
        }
    };

    if hwnd != 0
        && let Err(e) = unsafe { op.SetOwnerWindow(HWND(hwnd as *mut core::ffi::c_void)) }
    {
        return DeleteChunkOutcome::all_failed(
            paths,
            format!("Shell 操作の owner window を設定できません: {e}"),
        );
    }
    if let Err(e) = unsafe {
        op.SetOperationFlags(if require_recycle {
            required_recycle_flags()
        } else {
            recycle_flags()
        })
    } {
        return DeleteChunkOutcome::all_failed(
            paths,
            format!("Shell 操作フラグを設定できません: {e}"),
        );
    }

    let mut succeeded = Vec::new();
    let mut failed = Vec::new();
    let mut scheduled = Vec::new();
    let mut scheduled_folders = Vec::new();
    for path in paths {
        let wide = wide_null_path(path);
        let item: IShellItem = match unsafe {
            SHCreateItemFromParsingName(
                PCWSTR(wide.as_ptr()),
                None::<&windows::Win32::System::Com::IBindCtx>,
            )
        } {
            Ok(item) => item,
            Err(e) => {
                if !require_recycle && path_is_gone(path) {
                    succeeded.push(path.clone());
                } else {
                    failed.push((path.clone(), format!("対象を開けません: {e}")));
                }
                continue;
            }
        };
        let callback = require_recycle.then(|| Arc::new(std::sync::Mutex::new(None)));
        let sink: Option<IFileOperationProgressSink> = callback.as_ref().map(|result| {
            RequiredRecycleSink {
                result: Arc::clone(result),
            }
            .into()
        });
        if let Err(e) = unsafe { op.DeleteItem(&item, sink.as_ref()) } {
            if !require_recycle && path_is_gone(path) {
                succeeded.push(path.clone());
            } else {
                failed.push((path.clone(), format!("削除を予約できません: {e}")));
            }
            continue;
        }
        scheduled.push((path.clone(), callback));
        // This chunk boundary has no retained GridItem kind (also used by Append Undo).
        // Classify on the worker, after scheduling succeeds. Shell's SFGAO_FOLDER can
        // also describe a ZIP namespace, so use the physical filesystem kind instead.
        match std::fs::metadata(path) {
            Ok(metadata) if metadata.is_dir() => scheduled_folders.push(path.clone()),
            Ok(_) => {}
            Err(error) => crate::logger::log(format!(
                "[delete] mutation fence cannot classify {}: {error}",
                path.display()
            )),
        }
    }

    if scheduled.is_empty() {
        return DeleteChunkOutcome {
            succeeded,
            failed,
            shell_aborted: false,
            retryable: false,
        };
    }

    let (perform_error, shell_aborted) = {
        let _fence = crate::mutation_fence::begin(&scheduled_folders);
        let perform_error = unsafe { op.PerformOperations() }.err();
        let shell_aborted = unsafe { op.GetAnyOperationsAborted() }
            .map(|v| v.as_bool())
            .unwrap_or(false);
        (perform_error, shell_aborted)
    };
    let retryable = is_retryable_shell_failure(
        shell_aborted,
        perform_error.as_ref().map(|error| error.code().0),
    );

    for (path, callback) in scheduled {
        if require_recycle {
            match completed_required_recycle(
                callback
                    .expect("required policy owns each callback")
                    .lock()
                    .unwrap()
                    .take(),
            ) {
                Ok(()) => succeeded.push(path),
                Err(error) => failed.push((path, error)),
            }
        } else if path_is_gone(&path) {
            succeeded.push(path);
        } else {
            let msg = if let Some(e) = &perform_error {
                format!("削除に失敗しました: {e}")
            } else if shell_aborted {
                "Shell 操作が中断されました".to_string()
            } else {
                "削除後も対象が残っています".to_string()
            };
            failed.push((path, msg));
        }
    }

    DeleteChunkOutcome {
        succeeded,
        failed,
        shell_aborted,
        retryable,
    }
}

#[cfg(not(windows))]
fn recycle_chunk(_hwnd: isize, paths: &[PathBuf]) -> DeleteChunkOutcome {
    DeleteChunkOutcome::all_failed(
        paths,
        "recycle bin not supported on this platform".to_string(),
    )
}

#[cfg(windows)]
fn wide_null_path(path: &std::path::Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;

    path.as_os_str()
        .encode_wide()
        .map(|ch| if ch == b'/' as u16 { b'\\' as u16 } else { ch })
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(windows)]
fn path_is_gone(path: &std::path::Path) -> bool {
    path.try_exists().map(|exists| !exists).unwrap_or(false)
}

#[cfg(test)]
mod worker_tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn dummy_paths(count: usize) -> Vec<PathBuf> {
        (0..count)
            .map(|idx| PathBuf::from(format!(r"C:\tmp\delete-test-{idx}.jpg")))
            .collect()
    }

    fn failed_outcome(paths: &[PathBuf], shell_aborted: bool) -> DeleteChunkOutcome {
        DeleteChunkOutcome {
            succeeded: Vec::new(),
            failed: paths
                .iter()
                .cloned()
                .map(|path| (path, "simulated failure".to_string()))
                .collect(),
            shell_aborted,
            retryable: shell_aborted,
        }
    }

    fn batch_counts(msg: &DeleteMsg) -> (usize, usize) {
        match msg {
            DeleteMsg::Batch {
                succeeded, failed, ..
            } => (succeeded.len(), failed.len()),
            DeleteMsg::Done { .. } | DeleteMsg::DoneWithStack { .. } => panic!("expected Batch"),
        }
    }

    fn done_canceled(msg: &DeleteMsg) -> bool {
        match msg {
            DeleteMsg::Done { canceled, .. } | DeleteMsg::DoneWithStack { canceled, .. } => {
                *canceled
            }
            DeleteMsg::Batch { .. } => panic!("expected Done"),
        }
    }

    #[test]
    fn retry_decision_accepts_abort_and_sharing_hresult() {
        assert!(is_retryable_shell_failure(true, None));
        assert!(is_retryable_shell_failure(
            false,
            Some(0x8007_0020_u32 as i32)
        ));
        assert!(is_retryable_shell_failure(
            false,
            Some(0x8027_0027_u32 as i32)
        ));
        assert!(!is_retryable_shell_failure(false, None));
        assert!(!is_retryable_shell_failure(
            false,
            Some(0x8007_0005_u32 as i32)
        ));
    }

    #[test]
    fn section1451_declined_shell_operation_is_not_retried() {
        let paths = dummy_paths(2);
        for (hresult, expected_calls) in [
            (None, 2),
            (Some(0x8027_0027_u32 as i32), 2),
            (Some(0x8027_0000_u32 as i32), 1),
            (Some(0x8007_04c7_u32 as i32), 1),
        ] {
            let mut calls = 0;
            let outcome =
                recycle_chunk_with_retry(0, &paths, &AtomicBool::new(false), &mut |_, chunk| {
                    calls += 1;
                    assert_eq!(chunk, paths.as_slice());
                    if calls == 1 {
                        let mut outcome = failed_outcome(chunk, true);
                        outcome.retryable = is_retryable_shell_failure(true, hresult);
                        outcome
                    } else {
                        DeleteChunkOutcome {
                            succeeded: chunk.to_vec(),
                            failed: Vec::new(),
                            shell_aborted: false,
                            retryable: false,
                        }
                    }
                });
            assert_eq!(calls, expected_calls, "{hresult:?}");
            assert_eq!(
                outcome.succeeded.len(),
                if expected_calls == 2 { 2 } else { 0 }
            );
        }
    }

    #[test]
    fn section1451_chunks_respect_half_capacity_and_smallest_volume() {
        // Each index supplies the logical bytes and volume limit; no disk or registry access.
        let fixtures = [
            (20, Some(100)),
            (30, Some(100)),
            (51, Some(100)),
            (15, Some(100)),
            (10, Some(40)),
            (5, Some(40)),
            (0, Some(100)),
            (4, Some(100)),
        ];
        let paths: Vec<_> = (0..fixtures.len())
            .map(|i| PathBuf::from(i.to_string()))
            .collect();
        let index = |path: &Path| path.to_str().unwrap().parse::<usize>().unwrap();
        let mut capacity = |path: &Path| fixtures[index(path)].1;
        let measure = |path: &Path, limit: u64, items: Option<usize>, _: &AtomicBool| {
            assert_eq!(items, Some(10_000));
            let index = index(path);
            if index == 6 {
                return DeleteSize::Unknown;
            }
            if fixtures[index].0 > limit {
                DeleteSize::OverBytes
            } else {
                DeleteSize::Complete(fixtures[index].0)
            }
        };
        let mut remaining = paths.as_slice();
        let mut chunks = Vec::new();
        while !remaining.is_empty() {
            let count =
                next_recycle_chunk_len(remaining, &AtomicBool::new(false), &mut capacity, measure)
                    .unwrap();
            let (chunk, rest) = remaining.split_at(count);
            chunks.push(chunk.to_vec());
            remaining = rest;
        }
        assert_eq!(
            chunks.iter().map(Vec::len).collect::<Vec<_>>(),
            [2, 1, 1, 2, 1, 1]
        );
        assert_eq!(chunks.into_iter().flatten().collect::<Vec<_>>(), paths);
    }

    #[test]
    fn section1451_chunks_unknown_capacity_and_single_target_do_not_measure() {
        let paths = dummy_paths(FILE_OPERATION_CHUNK_SIZE + 1);
        let cancel = AtomicBool::new(false);
        for capacity in [None, Some(100)] {
            let count =
                next_recycle_chunk_len(&paths, &cancel, &mut |_| capacity, |_, _, items, _| {
                    assert_eq!(items, Some(10_000));
                    DeleteSize::Complete(0)
                });
            assert_eq!(count, Some(FILE_OPERATION_CHUNK_SIZE));
        }
        assert_eq!(
            next_recycle_chunk_len(&paths, &cancel, &mut |_| None, |_, _, _, _| panic!(
                "unknown volume must not be measured"
            ),),
            Some(FILE_OPERATION_CHUNK_SIZE)
        );
        assert_eq!(
            next_recycle_chunk_len(
                &paths[..1],
                &cancel,
                &mut |_| panic!("single target must not look up capacity"),
                |_, _, _, _| panic!("single target must not be measured"),
            ),
            Some(1)
        );
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            next_recycle_chunk_len(
                &paths,
                &cancel,
                &mut |_| panic!("canceled"),
                |_, _, _, _| panic!("canceled"),
            ),
            None
        );
    }

    #[test]
    fn section1451_recall_and_offline_attributes_are_unknown_but_local_reparse_is_countable() {
        const REPARSE_POINT: u32 = 0x400;
        const DIRECTORY: u32 = 0x10;
        for attributes in [0, REPARSE_POINT, REPARSE_POINT | DIRECTORY, 0x80000] {
            assert!(!delete_attributes_unavailable(attributes));
        }
        for unavailable in [0x1000, 0x40000, 0x400000] {
            assert!(delete_attributes_unavailable(unavailable));
            assert!(delete_attributes_unavailable(
                unavailable | REPARSE_POINT | DIRECTORY
            ));
        }
    }

    #[test]
    fn section1451_size_measurement_counts_logical_bytes_and_stops() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("folder");
        std::fs::create_dir_all(folder.join("nested")).unwrap();
        std::fs::write(folder.join("top.jpg"), [0u8; 20]).unwrap();
        std::fs::write(folder.join("nested/inside.jpg"), [0u8; 30]).unwrap();
        let cancel = AtomicBool::new(false);
        assert_eq!(
            measure_delete_size(&folder, 50, None, &cancel),
            DeleteSize::Complete(50)
        );
        assert_eq!(
            measure_delete_size(&folder, 49, None, &cancel),
            DeleteSize::OverBytes
        );
        assert_eq!(
            measure_delete_size(&folder, 50, Some(3), &cancel),
            DeleteSize::Unknown
        );
        assert_eq!(
            measure_delete_size(&folder.join("missing"), 0, None, &cancel),
            DeleteSize::Unknown
        );
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            measure_delete_size(&folder, 50, None, &cancel),
            DeleteSize::Canceled
        );
    }

    #[cfg(windows)]
    #[test]
    fn section1451_size_measurement_never_enters_junction_or_selected_junction() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        let outside = temp.path().join("outside");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(root.join("inside.jpg"), [0u8; 10]).unwrap();
        std::fs::write(outside.join("outside.jpg"), [0u8; 100]).unwrap();
        let link = root.join("junction");
        let _junction = crate::addon::TestJunction::new(&link, &outside);
        let cancel = AtomicBool::new(false);
        assert_eq!(
            measure_delete_size(&root, 10, None, &cancel),
            DeleteSize::Unknown
        );
        assert_eq!(
            measure_delete_size(&link, 0, None, &cancel),
            DeleteSize::Unknown
        );
    }

    #[test]
    fn section1451_worker_count_batches_never_read_capacity_or_size() {
        let temp = tempfile::tempdir().unwrap();
        let paths: Vec<_> = (0..FILE_OPERATION_CHUNK_SIZE * 2 + 1)
            .map(|i| temp.path().join(format!("{i}.jpg")))
            .collect();
        let scopes = paths
            .iter()
            .cloned()
            .map(DeleteSourceScope::Exact)
            .collect();
        let (tx, rx) = mpsc::channel();
        let mut batches = Vec::new();
        run_worker_with_recycler_scoped(
            temp.path(),
            paths.clone(),
            scopes,
            0,
            Arc::new(AtomicBool::new(false)),
            tx,
            false,
            None,
            DeleteBatching::ByCount,
            |_| panic!("ByCount must not read capacity"),
            |_, _, _, _| panic!("ByCount must not measure size"),
            |_, chunk| {
                batches.push(chunk.to_vec());
                DeleteChunkOutcome {
                    succeeded: chunk.to_vec(),
                    failed: vec![],
                    shell_aborted: false,
                    retryable: false,
                }
            },
            |_, _| panic!("PDF enumeration is disabled"),
            |_, _, _| Default::default(),
            |_, _| panic!("purge succeeded"),
        );
        assert_eq!(
            batches,
            paths
                .chunks(100)
                .map(<[PathBuf]>::to_vec)
                .collect::<Vec<_>>()
        );
        assert_eq!(rx.try_iter().count(), 4);
    }

    #[test]
    fn section1451_worker_passes_each_path_once_in_capacity_batches() {
        let temp = tempfile::tempdir().unwrap();
        let paths: Vec<_> = [20, 30, 51, 10, 30]
            .into_iter()
            .enumerate()
            .map(|(i, size)| {
                let path = temp.path().join(format!("{i}.jpg"));
                std::fs::write(&path, vec![0u8; size]).unwrap();
                path
            })
            .collect();
        let scopes = paths
            .iter()
            .cloned()
            .map(DeleteSourceScope::Exact)
            .collect();
        let (tx, rx) = mpsc::channel();
        let mut batches = Vec::new();
        run_worker_with_recycler_scoped(
            temp.path(),
            paths.clone(),
            scopes,
            0,
            Arc::new(AtomicBool::new(false)),
            tx,
            false,
            None,
            DeleteBatching::BySize,
            |_| Some(100),
            measure_delete_size,
            |_, chunk| {
                batches.push(chunk.to_vec());
                DeleteChunkOutcome {
                    succeeded: chunk.to_vec(),
                    failed: vec![],
                    shell_aborted: false,
                    retryable: false,
                }
            },
            |_, _| panic!("PDF enumeration is disabled"),
            |scopes, _, _| {
                assert_eq!(scopes.len(), paths.len());
                Default::default()
            },
            |_, _| panic!("purge succeeded"),
        );
        assert_eq!(
            batches,
            vec![
                paths[..2].to_vec(),
                paths[2..3].to_vec(),
                paths[3..].to_vec()
            ]
        );
        let messages: Vec<_> = rx.try_iter().collect();
        assert_eq!(messages.len(), 4);
        assert!(!done_canceled(&messages[3]));
    }

    #[test]
    fn section1451_worker_cancellation_during_next_measurement_purges_only_completed_chunk() {
        let temp = tempfile::tempdir().unwrap();
        let paths: Vec<_> = (0..3)
            .map(|i| temp.path().join(format!("{i}.jpg")))
            .collect();
        for path in &paths {
            std::fs::write(path, [0u8; 30]).unwrap();
        }
        let scopes = paths
            .iter()
            .cloned()
            .map(DeleteSourceScope::Exact)
            .collect();
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let mut calls = 0;
        let mut measurements = 0;
        let mut purged = Vec::new();
        run_worker_with_recycler_scoped(
            temp.path(),
            paths.clone(),
            scopes,
            0,
            Arc::clone(&cancel),
            tx,
            false,
            None,
            DeleteBatching::BySize,
            |_| {
                measurements += 1;
                if measurements == 3 {
                    cancel.store(true, Ordering::Relaxed);
                }
                Some(100)
            },
            measure_delete_size,
            |_, chunk| {
                calls += 1;
                assert_eq!(chunk, &paths[..1]);
                DeleteChunkOutcome {
                    succeeded: chunk.to_vec(),
                    failed: vec![],
                    shell_aborted: false,
                    retryable: false,
                }
            },
            |_, _| panic!("PDF enumeration is disabled"),
            |scopes, _, _| {
                purged.extend_from_slice(scopes);
                Default::default()
            },
            |_, _| panic!("purge succeeded"),
        );
        assert_eq!(calls, 1);
        assert_eq!(purged, vec![DeleteSourceScope::Exact(paths[0].clone())]);
        let messages: Vec<_> = rx.try_iter().collect();
        assert_eq!(messages.len(), 2);
        assert_eq!(batch_counts(&messages[0]), (1, 0));
        assert!(done_canceled(&messages[1]));
    }

    #[test]
    fn retry_requeues_only_failed_paths() {
        let paths = dummy_paths(2);
        let cancel = AtomicBool::new(false);
        let mut calls = 0;
        let outcome = recycle_chunk_with_retry(0, &paths, &cancel, &mut |_hwnd, chunk| {
            calls += 1;
            if calls == 1 {
                DeleteChunkOutcome {
                    succeeded: vec![chunk[0].clone()],
                    failed: vec![(chunk[1].clone(), String::new())],
                    shell_aborted: true,
                    retryable: true,
                }
            } else {
                DeleteChunkOutcome {
                    succeeded: chunk.to_vec(),
                    failed: Vec::new(),
                    shell_aborted: false,
                    retryable: false,
                }
            }
        });
        assert_eq!(calls, 2);
        assert_eq!(outcome.succeeded, paths);
        assert!(outcome.failed.is_empty());
    }

    #[test]
    fn worker_continues_after_failed_chunk() {
        let paths = dummy_paths(FILE_OPERATION_CHUNK_SIZE + 1);
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let mut calls = 0usize;

        run_worker_with_recycler(
            tempfile::tempdir().unwrap().path(),
            paths,
            0,
            cancel,
            tx,
            false,
            |_hwnd, chunk| {
                calls += 1;
                failed_outcome(chunk, false)
            },
            |_paths, _cancel| Vec::new(),
            |_succeeded, _pdf_paths, _guard| crate::rename_key_migration::PurgeReport::default(),
            |_succeeded, _pdf_paths| false,
        );

        let messages: Vec<_> = rx.try_iter().collect();
        assert_eq!(calls, 2, "shell_aborted chunk must not stop later chunks");
        assert_eq!(messages.len(), 3);
        assert_eq!(batch_counts(&messages[0]), (0, FILE_OPERATION_CHUNK_SIZE));
        assert_eq!(batch_counts(&messages[1]), (0, 1));
        assert!(!done_canceled(&messages[2]));
    }

    #[test]
    fn worker_stops_after_miv_cancel_at_chunk_boundary() {
        let paths = dummy_paths(FILE_OPERATION_CHUNK_SIZE + 1);
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_for_recycler = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let mut calls = 0usize;

        run_worker_with_recycler(
            tempfile::tempdir().unwrap().path(),
            paths,
            0,
            cancel,
            tx,
            false,
            |_hwnd, chunk| {
                calls += 1;
                cancel_for_recycler.store(true, Ordering::Relaxed);
                failed_outcome(chunk, false)
            },
            |_paths, _cancel| Vec::new(),
            |_succeeded, _pdf_paths, _guard| crate::rename_key_migration::PurgeReport::default(),
            |_succeeded, _pdf_paths| false,
        );

        let messages: Vec<_> = rx.try_iter().collect();
        assert_eq!(calls, 1, "mIV cancel should stop before the next chunk");
        assert_eq!(messages.len(), 2);
        assert_eq!(batch_counts(&messages[0]), (0, FILE_OPERATION_CHUNK_SIZE));
        assert!(done_canceled(&messages[1]));
    }

    #[test]
    fn worker_purges_all_succeeded_chunks_once_at_tail() {
        let paths = dummy_paths(FILE_OPERATION_CHUNK_SIZE * 2 + 1);
        let expected = paths.clone();
        let (tx, rx) = mpsc::channel();
        let mut recycle_calls = 0usize;
        let mut purge_calls = 0usize;
        let mut purged = Vec::new();

        run_worker_with_recycler(
            tempfile::tempdir().unwrap().path(),
            paths,
            0,
            Arc::new(AtomicBool::new(false)),
            tx,
            false,
            |_hwnd, chunk| {
                recycle_calls += 1;
                DeleteChunkOutcome {
                    succeeded: chunk.to_vec(),
                    failed: Vec::new(),
                    shell_aborted: false,
                    retryable: false,
                }
            },
            |_paths, _cancel| Vec::new(),
            |removed, _pdf_paths, _guard| {
                purge_calls += 1;
                purged.extend_from_slice(removed);
                crate::rename_key_migration::PurgeReport::default()
            },
            |_succeeded, _pdf_paths| false,
        );

        assert_eq!(recycle_calls, 3);
        assert_eq!(purge_calls, 1, "purge must not scale with chunk count");
        assert_eq!(purged, expected);
        let messages = rx.try_iter().collect::<Vec<_>>();
        assert_eq!(messages.len(), 4);
        assert!(!done_canceled(&messages[3]));
    }

    #[test]
    fn cancellation_purges_only_already_recycled_successes() {
        let paths = dummy_paths(FILE_OPERATION_CHUNK_SIZE + 1);
        let expected = paths[..FILE_OPERATION_CHUNK_SIZE].to_vec();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_for_recycler = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let mut recycle_calls = 0usize;
        let mut purge_calls = 0usize;
        let mut purged = Vec::new();

        run_worker_with_recycler(
            tempfile::tempdir().unwrap().path(),
            paths,
            0,
            cancel,
            tx,
            false,
            |_hwnd, chunk| {
                recycle_calls += 1;
                cancel_for_recycler.store(true, Ordering::Relaxed);
                DeleteChunkOutcome {
                    succeeded: chunk.to_vec(),
                    failed: Vec::new(),
                    shell_aborted: false,
                    retryable: false,
                }
            },
            |_paths, _cancel| Vec::new(),
            |removed, _pdf_paths, _guard| {
                purge_calls += 1;
                purged.extend_from_slice(removed);
                crate::rename_key_migration::PurgeReport::default()
            },
            |_succeeded, _pdf_paths| false,
        );

        assert_eq!(recycle_calls, 1);
        assert_eq!(purge_calls, 1);
        assert_eq!(purged, expected);
        let messages = rx.try_iter().collect::<Vec<_>>();
        assert_eq!(messages.len(), 2);
        assert_eq!(batch_counts(&messages[0]), (FILE_OPERATION_CHUNK_SIZE, 0));
        assert!(done_canceled(&messages[1]));
    }

    #[test]
    fn empty_pdf_password_store_skips_pdf_tree_collection() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("pdf_passwords.json"), b"{}").unwrap();
        let has_pdf_passwords = crate::pdf_passwords::PdfPasswordStore::has_entries_at(temp.path());
        assert!(!has_pdf_passwords);
        let root = temp.path().join("folder");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("nested.pdf"), b"pdf").unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut collect_calls = 0usize;
        let mut purge_pdf_paths = Vec::new();

        run_worker_with_recycler(
            tempfile::tempdir().unwrap().path(),
            vec![root],
            0,
            Arc::new(AtomicBool::new(false)),
            tx,
            has_pdf_passwords,
            |_hwnd, chunk| DeleteChunkOutcome {
                succeeded: chunk.to_vec(),
                failed: Vec::new(),
                shell_aborted: false,
                retryable: false,
            },
            |paths, cancel| {
                collect_calls += 1;
                collect_pdf_paths_for_delete(paths, cancel)
            },
            |_removed, pdf_paths, _guard| {
                purge_pdf_paths.extend_from_slice(pdf_paths);
                crate::rename_key_migration::PurgeReport::default()
            },
            |_succeeded, _pdf_paths| false,
        );

        assert_eq!(collect_calls, 0, "read_dir traversal must be skipped");
        assert!(purge_pdf_paths.is_empty());
        std::fs::write(
            temp.path().join("pdf_passwords.json"),
            br#"{"hash":"cipher"}"#,
        )
        .unwrap();
        assert!(crate::pdf_passwords::PdfPasswordStore::has_entries_at(
            temp.path()
        ));
    }

    #[test]
    fn pdf_candidates_include_nested_files_without_neighbor_prefixes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("book");
        std::fs::create_dir_all(root.join("nested")).unwrap();
        let top = root.join("top.pdf");
        let nested = root.join("nested").join("inside.PDF");
        std::fs::write(&top, b"pdf").unwrap();
        std::fs::write(&nested, b"pdf").unwrap();
        std::fs::write(root.join("keep.jpg"), b"jpg").unwrap();

        let mut found =
            collect_pdf_paths_for_delete(std::slice::from_ref(&root), &AtomicBool::new(false));
        found.sort();
        let mut expected = vec![top, nested];
        expected.sort();
        assert_eq!(found, expected);
        assert!(path_matches_removed(&found[0], std::slice::from_ref(&root)));
        assert!(!path_matches_removed(
            &temp.path().join("book2").join("other.pdf"),
            std::slice::from_ref(&root)
        ));
    }

    #[test]
    fn worker_hard_purges_only_shell_succeeded_paths() {
        let temp = tempfile::tempdir().unwrap();
        let succeeded = PathBuf::from(r"C:\pics\gone.jpg");
        let failed = PathBuf::from(r"C:\pics\keep.jpg");
        let db = crate::rating_db::RatingDb::open_at(temp.path().join("rating.db")).unwrap();
        let succeeded_key = crate::adjustment_db::normalize_path(&succeeded);
        let failed_key = crate::adjustment_db::normalize_path(&failed);
        db.set(&succeeded_key, 5).unwrap();
        db.set(&failed_key, 4).unwrap();

        let (tx, rx) = mpsc::channel();
        run_worker_with_recycler(
            temp.path(),
            vec![succeeded.clone(), failed.clone()],
            0,
            Arc::new(AtomicBool::new(false)),
            tx,
            false,
            |_hwnd, _chunk| DeleteChunkOutcome {
                succeeded: vec![succeeded.clone()],
                failed: vec![(failed.clone(), "simulated failure".to_string())],
                shell_aborted: false,
                retryable: false,
            },
            |_paths, _cancel| Vec::new(),
            |removed, pdf_paths, guard| {
                crate::rename_key_migration::purge_removed_paths_guarded_at(
                    temp.path(),
                    removed,
                    pdf_paths,
                    guard,
                )
            },
            |_succeeded, _pdf_paths| false,
        );

        let messages = rx.try_iter().collect::<Vec<_>>();
        assert_eq!(batch_counts(&messages[0]), (1, 1));
        assert_eq!(db.get(&succeeded_key), 0);
        assert_eq!(db.get(&failed_key), 4);
    }

    #[test]
    fn delete_worker_guards_exact_descendants_without_waiting_for_unrelated_keys() {
        let temp = tempfile::tempdir().unwrap();
        crate::content_identity::initialize_identity_db_for_delete_test(
            &temp.path().join("content_identity.db"),
        )
        .unwrap();

        let run = |scope: DeleteSourceScope| {
            let data_dir = temp.path().to_path_buf();
            let removed = match &scope {
                DeleteSourceScope::Exact(path) | DeleteSourceScope::Tree(path) => path.clone(),
            };
            let (done_tx, done_rx) = mpsc::channel();
            let worker = std::thread::spawn(move || {
                let (tx, _rx) = mpsc::channel();
                run_worker_with_recycler_scoped(
                    &data_dir,
                    vec![removed],
                    vec![scope],
                    0,
                    Arc::new(AtomicBool::new(false)),
                    tx,
                    false,
                    None,
                    DeleteBatching::ByCount,
                    |_| None,
                    measure_delete_size,
                    |_hwnd, paths| DeleteChunkOutcome {
                        succeeded: paths.to_vec(),
                        failed: Vec::new(),
                        shell_aborted: false,
                        retryable: false,
                    },
                    |_paths, _cancel| Vec::new(),
                    |scopes, pdf_paths, guard| {
                        let report = crate::rename_key_migration::purge_removed_scopes_guarded_at(
                            &data_dir, scopes, pdf_paths, guard,
                        );
                        assert!(report.errors.is_empty(), "{:?}", report.errors);
                        report
                    },
                    |_paths, _pdf_paths| false,
                );
                done_tx.send(()).unwrap();
            });
            (worker, done_rx)
        };
        let hold = |book: PathBuf| {
            let (ready_tx, ready_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let holder = std::thread::spawn(move || {
                crate::pdf_loader::with_epub_pin_guard(&book, || {
                    ready_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                });
            });
            ready_rx.recv().unwrap();
            (holder, release_tx)
        };

        let file = temp.path().join("cover.png");
        let (holder, release) = hold(file.join("child.epub"));
        let (worker, done) = run(DeleteSourceScope::Exact(temp.path().join("other.png")));
        let unrelated_finished = done.recv_timeout(std::time::Duration::from_secs(2)).is_ok();
        release.send(()).unwrap();
        holder.join().unwrap();
        worker.join().unwrap();
        assert!(
            unrelated_finished,
            "a non-overlapping Exact delete must not wait"
        );

        let (holder, release) = hold(file.join("child.epub"));
        let (worker, done) = run(DeleteSourceScope::Exact(file));
        let exact_finished_early = done
            .recv_timeout(std::time::Duration::from_millis(200))
            .is_ok();
        release.send(()).unwrap();
        if !exact_finished_early {
            done.recv_timeout(std::time::Duration::from_secs(2))
                .unwrap();
        }
        holder.join().unwrap();
        worker.join().unwrap();
        assert!(
            !exact_finished_early,
            "an Exact delete must cover its slash descendants"
        );

        let folder = temp.path().join("deleted.books.v2");
        let (holder, release) = hold(folder.join("child.epub"));
        let (worker, done) = run(DeleteSourceScope::Tree(folder));
        let tree_finished_early = done
            .recv_timeout(std::time::Duration::from_millis(200))
            .is_ok();
        release.send(()).unwrap();
        if !tree_finished_early {
            done.recv_timeout(std::time::Duration::from_secs(2))
                .unwrap();
        }
        holder.join().unwrap();
        worker.join().unwrap();
        assert!(
            !tree_finished_early,
            "a deleted folder must cover EPUB descendants"
        );
    }

    #[test]
    fn shell_delete_keeps_epub_backfill_out_until_purge_finishes() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let files = temp.path().join("files");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&files).unwrap();
        let removed = files.join("cover.png");
        std::fs::write(&removed, b"old image").unwrap();
        let db_path = data_dir.join("content_identity.db");
        crate::content_identity::initialize_identity_db_for_delete_test(&db_path).unwrap();

        let (shell_done_tx, shell_done_rx) = mpsc::channel();
        let (release_shell_tx, release_shell_rx) = mpsc::channel();
        let (purge_entered_tx, purge_entered_rx) = mpsc::channel();
        let worker_removed = removed.clone();
        let worker_data = data_dir.clone();
        let worker = std::thread::spawn(move || {
            let (tx, _rx) = mpsc::channel();
            run_worker_with_recycler_scoped(
                &worker_data,
                vec![worker_removed.clone()],
                vec![DeleteSourceScope::Exact(worker_removed.clone())],
                0,
                Arc::new(AtomicBool::new(false)),
                tx,
                false,
                None,
                DeleteBatching::ByCount,
                |_| None,
                measure_delete_size,
                |_hwnd, paths| {
                    std::fs::remove_file(&worker_removed).unwrap();
                    shell_done_tx.send(()).unwrap();
                    release_shell_rx.recv().unwrap();
                    DeleteChunkOutcome {
                        succeeded: paths.to_vec(),
                        failed: Vec::new(),
                        shell_aborted: false,
                        retryable: false,
                    }
                },
                |_paths, _cancel| Vec::new(),
                |scopes, pdf_paths, guard| {
                    purge_entered_tx.send(()).unwrap();
                    let report = crate::rename_key_migration::purge_removed_scopes_guarded_at(
                        &worker_data,
                        scopes,
                        pdf_paths,
                        guard,
                    );
                    assert!(report.errors.is_empty(), "{:?}", report.errors);
                    report
                },
                |_paths, _pdf_paths| false,
            );
        });

        shell_done_rx.recv().unwrap();
        std::fs::create_dir(&removed).unwrap();
        let book = removed.join("book.epub");
        std::fs::write(&book, b"new EPUB source").unwrap();
        let (write_started_tx, write_started_rx) = mpsc::channel();
        let (write_done_tx, write_done_rx) = mpsc::channel();
        let writer_db = db_path.clone();
        let writer_book = book.clone();
        let writer = std::thread::spawn(move || {
            write_started_tx.send(()).unwrap();
            let result = crate::content_identity::backfill_epub_after_delete_for_test(
                &writer_book,
                &writer_db,
            );
            write_done_tx.send(result).unwrap();
        });
        write_started_rx.recv().unwrap();
        let early_write = write_done_rx
            .recv_timeout(std::time::Duration::from_millis(200))
            .ok();
        let wrote_before_purge = early_write.is_some();
        release_shell_tx.send(()).unwrap();
        purge_entered_rx.recv().unwrap();
        worker.join().unwrap();
        let result = early_write.unwrap_or_else(|| {
            write_done_rx
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap()
        });
        writer.join().unwrap();
        result.unwrap();
        assert!(
            !wrote_before_purge,
            "backfill must wait from Shell delete through purge"
        );
        let db = rusqlite::Connection::open(db_path).unwrap();
        let key = crate::path_key::normalize_keep_drive(&book);
        let exists: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM edit_origin WHERE file_key = ?1)",
                [&key],
                |row| row.get(0),
            )
            .unwrap();
        assert!(exists, "the post-purge EPUB ledger row must survive");
    }

    #[test]
    fn final_purge_failure_is_persisted_for_idle_retry() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let files = temp.path().join("files");
        std::fs::create_dir(&data_dir).unwrap();
        std::fs::create_dir(&files).unwrap();
        let removed = files.join("gone.jpg");
        let (tx, rx) = mpsc::channel();
        let mut purge_calls = 0usize;
        let journal_data_dir = data_dir.clone();

        run_worker_with_recycler(
            tempfile::tempdir().unwrap().path(),
            vec![removed.clone()],
            0,
            Arc::new(AtomicBool::new(false)),
            tx,
            false,
            |_hwnd, _chunk| DeleteChunkOutcome {
                succeeded: vec![removed.clone()],
                failed: Vec::new(),
                shell_aborted: false,
                retryable: false,
            },
            |_paths, _cancel| Vec::new(),
            |_removed, _pdf_paths, _guard| {
                purge_calls += 1;
                crate::rename_key_migration::PurgeReport {
                    rows: 0,
                    db_open_count: 0,
                    errors: vec!["simulated database lock".into()],
                    store_mutations: Default::default(),
                }
            },
            |removed, pdf_paths| {
                crate::metadata_cleanup::journal_failed_delete_purge(
                    &journal_data_dir,
                    removed,
                    pdf_paths,
                )
            },
        );

        assert_eq!(purge_calls, 4, "initial attempt plus three retries");
        let messages = rx.try_iter().collect::<Vec<_>>();
        assert!(messages.iter().any(|message| matches!(
            message,
            DeleteMsg::Batch {
                purge_deferred: true,
                ..
            }
        )));
        assert!(
            data_dir
                .join(crate::metadata_cleanup::DELETE_PURGE_JOURNAL_FILE)
                .exists()
        );
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::sync::Arc;
    use windows::Win32::UI::Shell::{
        FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, FOFX_RECYCLEONDELETE,
    };

    #[test]
    fn recycle_flags_include_nuke_warning() {
        // DI-1 回帰ガード: FOF_WANTNUKEWARNING が外れると、ゴミ箱不可時に無言で完全削除
        // されるようになってしまう。削除フラグから外さないこと。
        assert_ne!(
            super::recycle_flags().0 & FOF_WANTNUKEWARNING.0,
            0,
            "FOF_WANTNUKEWARNING must stay set so non-recyclable targets prompt before permanent delete"
        );
    }

    #[test]
    fn recycle_flags_request_recycle_with_miv_owned_ui() {
        let flags = super::recycle_flags().0;
        assert_ne!(
            flags & FOFX_RECYCLEONDELETE.0,
            0,
            "IFileOperation delete must target the recycle bin"
        );
        let miv_owned_ui_flags = FOF_NOCONFIRMATION.0 | FOF_NOERRORUI.0 | FOF_SILENT.0;
        assert_eq!(
            flags & miv_owned_ui_flags,
            miv_owned_ui_flags,
            "mIV owns delete confirmation/progress UI; Shell UI should stay quiet except the nuke warning"
        );
    }

    #[test]
    fn section1373_recycle_requires_success_hresult_and_nonnull_recycle_item() {
        assert!(super::required_recycle_callback_result(0, true).is_ok());
        assert!(super::required_recycle_callback_result(1, true).is_ok());
        assert!(super::required_recycle_callback_result(0x80004005_u32 as i32, true).is_err());
        assert!(super::required_recycle_callback_result(0, false).is_err());
        assert!(super::required_recycle_callback_result(0x80004005_u32 as i32, false).is_err());
        assert!(super::completed_required_recycle(None).is_err());
        assert!(super::completed_required_recycle(Some(Ok(()))).is_ok());
        assert!(super::completed_required_recycle(Some(Err("failure".into()))).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn section1373_required_sink_rejects_permanent_delete_before_shell_executes() {
        use windows::Win32::UI::Shell::{
            IFileOperationProgressSink, IShellItem, TSF_DELETE_RECYCLE_IF_POSSIBLE,
        };
        let result = Arc::new(std::sync::Mutex::new(None));
        let sink: IFileOperationProgressSink = super::RequiredRecycleSink {
            result: Arc::clone(&result),
        }
        .into();
        assert!(
            unsafe {
                sink.PreDeleteItem(TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32, None::<&IShellItem>)
            }
            .is_ok()
        );
        assert!(result.lock().unwrap().is_none());
        assert!(unsafe { sink.PreDeleteItem(0, None::<&IShellItem>) }.is_err());
        assert!(result.lock().unwrap().as_ref().unwrap().is_err());
    }

    #[cfg(windows)]
    #[test]
    fn section1373_required_flags_fail_without_permanent_delete_confirmation() {
        use windows::Win32::UI::Shell::{
            FOF_WANTNUKEWARNING, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE,
        };
        let flags = super::required_recycle_flags().0;
        assert_ne!(flags & FOFX_RECYCLEONDELETE.0, 0);
        assert_ne!(flags & FOFX_EARLYFAILURE.0, 0);
        assert_eq!(flags & FOF_WANTNUKEWARNING.0, 0);
        assert_ne!(super::recycle_flags().0 & FOF_WANTNUKEWARNING.0, 0);
    }

    #[test]
    fn section1451_production_recycler_is_disabled_in_tests() {
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("missing.jpg");
        assert!(!missing.exists());
        let outcome = super::recycle_chunk(0, std::slice::from_ref(&missing));
        assert!(outcome.succeeded.is_empty());
        assert_eq!(outcome.failed.len(), 1);
        assert_eq!(outcome.failed[0].0, missing);
        assert!(outcome.failed[0].1.contains("disabled in tests"));
    }

    /// Real Shell regression: the process-shared ZIP directory cache prevents
    /// recycling its parent without a fence, and production recycle releases it.
    #[test]
    #[ignore = "uses the real Windows recycle bin with disposable folders"]
    fn fence_858b_real_recycle_cached_zip_folder() {
        struct CachedZipCleanup(std::path::PathBuf);
        impl Drop for CachedZipCleanup {
            fn drop(&mut self) {
                crate::zip_loader::retire_archive_directory_for_mutation(&self.0);
            }
        }

        let root = tempfile::Builder::new()
            .prefix("miv-fence-858b-recycle-")
            .tempdir_in(std::env::current_dir().unwrap())
            .unwrap();
        let red_folder = root.path().join("without-fence");
        let green_folder = root.path().join("with-fence");
        std::fs::create_dir(&red_folder).unwrap();
        std::fs::create_dir(&green_folder).unwrap();
        let red_zip = red_folder.join("cached.zip");
        let green_zip = green_folder.join("cached.zip");
        // Drop cache handles even if an assertion fails, before TempDir cleanup.
        let red_cleanup = CachedZipCleanup(red_zip.clone());
        let _green_cleanup = CachedZipCleanup(green_zip.clone());
        crate::zip_loader::fence_858b_cache_zip(&red_zip);
        crate::zip_loader::fence_858b_cache_zip(&green_zip);

        let red = crate::mutation_fence::without_fence_for_test(|| {
            super::recycle_chunk_real_for_ignored_test(0, std::slice::from_ref(&red_folder))
        });
        eprintln!(
            "858b recycle RED: succeeded={:?} failed={:?} aborted={} path_is_gone={}",
            red.succeeded,
            red.failed,
            red.shell_aborted,
            super::path_is_gone(&red_folder)
        );
        drop(red_cleanup);
        assert!(
            red.shell_aborted,
            "cached ZIP must interrupt parent recycle"
        );
        assert!(red.succeeded.is_empty());
        assert_eq!(red.failed.len(), 1);
        assert!(red_folder.exists());

        let green =
            super::recycle_chunk_real_for_ignored_test(0, std::slice::from_ref(&green_folder));
        eprintln!(
            "858b recycle GREEN: succeeded={:?} failed={:?} aborted={} path_is_gone={}",
            green.succeeded,
            green.failed,
            green.shell_aborted,
            super::path_is_gone(&green_folder)
        );
        assert!(green.failed.is_empty(), "{:?}", green.failed);
        assert!(!green.shell_aborted);
        assert_eq!(green.succeeded, vec![green_folder.clone()]);
        assert!(super::path_is_gone(&green_folder));
    }

    /// Observe the actual non-recycling Shell delete path, rather than using
    /// DeleteFileW as a proxy. A failure leaves the file for TempDir cleanup.
    #[test]
    #[ignore = "permanently deletes disposable files through real IFileOperation"]
    fn fence_858b_real_permanent_delete_held_zip_and_pdf() {
        use windows::Win32::System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        };
        use windows::Win32::UI::Shell::{
            FileOperation, IFileOperation, IFileOperationProgressSink, IShellItem,
            SHCreateItemFromParsingName,
        };
        use windows::core::{IUnknown, PCWSTR};

        struct ComGuard;
        impl Drop for ComGuard {
            fn drop(&mut self) {
                unsafe { CoUninitialize() };
            }
        }
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .unwrap();
        let _com = ComGuard;
        let permanent_delete = |label: &str, path: &std::path::Path| {
            let op: IFileOperation = unsafe {
                CoCreateInstance(&FileOperation, None::<&IUnknown>, CLSCTX_INPROC_SERVER)
            }
            .unwrap();
            // No ALLOWUNDO, RECYCLEONDELETE or ADDUNDORECORD: force the actual
            // permanent-delete route, while suppressing Shell prompts in this probe.
            unsafe { op.SetOperationFlags(FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) }
                .unwrap();
            let wide = super::wide_null_path(path);
            let item: IShellItem = unsafe {
                SHCreateItemFromParsingName(
                    PCWSTR(wide.as_ptr()),
                    None::<&windows::Win32::System::Com::IBindCtx>,
                )
            }
            .unwrap();
            unsafe { op.DeleteItem(&item, None::<&IFileOperationProgressSink>) }.unwrap();
            let returned = unsafe { op.PerformOperations() };
            let aborted = unsafe { op.GetAnyOperationsAborted() }.map(|value| value.as_bool());
            eprintln!(
                "858b permanent delete: {label}: returned={returned:?} aborted={aborted:?} path_is_gone={}",
                super::path_is_gone(path)
            );
        };

        let root = tempfile::Builder::new()
            .prefix("miv-fence-858b-permanent-")
            .tempdir_in(std::env::current_dir().unwrap())
            .unwrap();
        let zip = root.path().join("held.zip");
        crate::zip_loader::fence_858b_cache_zip(&zip);
        crate::zip_loader::retire_archive_directory_for_mutation(&zip);
        let held_zip = std::fs::File::open(&zip).unwrap();
        permanent_delete("ZIP held by Rust File", &zip);
        drop(held_zip);

        let pdf = root.path().join("held.pdf");
        std::fs::write(&pdf, crate::pdf_loader::probe_minimal_pdf_for_858b()).unwrap();
        let dll = std::path::Path::new("vendor/pdfium/bin");
        let bindings = pdfium_render::prelude::Pdfium::bind_to_library(
            pdfium_render::prelude::Pdfium::pdfium_platform_library_name_at_path(
                dll.to_str().unwrap(),
            ),
        )
        .unwrap();
        let pdfium = pdfium_render::prelude::Pdfium::new(bindings);
        let document = pdfium.load_pdf_from_file(&pdf, None).unwrap();
        permanent_delete("PDF held by in-process PDFium", &pdf);
        drop(document);
    }

    /// §1.858 B probe (ignored, prints only): recycle and plain delete of a file that
    /// mIV-style readers keep open, and recycle of a folder containing such a file.
    #[test]
    #[ignore]
    fn handle_858b_probe_delete_with_retained_handles() {
        use windows::Win32::System::Com::{
            COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
        };
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let root = tempfile::tempdir().unwrap();
        let report = |label: &str, path: &std::path::Path, outcome: super::DeleteChunkOutcome| {
            eprintln!(
                "858b delete probe: {label}: succeeded={} failed={:?} aborted={} gone={}",
                outcome.succeeded.len(),
                outcome.failed,
                outcome.shell_aborted,
                super::path_is_gone(path)
            );
        };
        // (a) Rust File (share R|W|D), as the ZIP directory cache holds it.
        let a = root.path().join("held.zip");
        std::fs::write(&a, b"probe").unwrap();
        let held = std::fs::File::open(&a).unwrap();
        report(
            "recycle file held by Rust File",
            &a,
            super::recycle_chunk_real_for_ignored_test(0, &[a.clone()]),
        );
        drop(held);
        let b = root.path().join("held2.zip");
        std::fs::write(&b, b"probe").unwrap();
        let held = std::fs::File::open(&b).unwrap();
        let removed = std::fs::remove_file(&b);
        eprintln!(
            "858b delete probe: DeleteFile on file held by Rust File: {removed:?} gone={}",
            super::path_is_gone(&b)
        );
        drop(held);
        // (b) PDFium in-process document.
        let c = root.path().join("held.pdf");
        std::fs::write(&c, crate::pdf_loader::probe_minimal_pdf_for_858b()).unwrap();
        let dll = std::path::Path::new("vendor/pdfium/bin");
        let bindings = pdfium_render::prelude::Pdfium::bind_to_library(
            pdfium_render::prelude::Pdfium::pdfium_platform_library_name_at_path(
                dll.to_str().unwrap(),
            ),
        )
        .unwrap();
        let pdfium = pdfium_render::prelude::Pdfium::new(bindings);
        let document = pdfium.load_pdf_from_file(&c, None).unwrap();
        report(
            "recycle PDF held by PDFium",
            &c,
            super::recycle_chunk_real_for_ignored_test(0, &[c.clone()]),
        );
        drop(document);
        let d = root.path().join("held2.pdf");
        std::fs::write(&d, crate::pdf_loader::probe_minimal_pdf_for_858b()).unwrap();
        let document = pdfium.load_pdf_from_file(&d, None).unwrap();
        let removed = std::fs::remove_file(&d);
        eprintln!(
            "858b delete probe: DeleteFile on PDF held by PDFium: {removed:?} gone={}",
            super::path_is_gone(&d)
        );
        drop(document);
        // (c) Folder containing a held file (expected to fail).
        let e = root.path().join("folder");
        std::fs::create_dir(&e).unwrap();
        let inner = e.join("inner.zip");
        std::fs::write(&inner, b"probe").unwrap();
        let held = std::fs::File::open(&inner).unwrap();
        report(
            "recycle folder containing a held file",
            &e,
            super::recycle_chunk_real_for_ignored_test(0, &[e.clone()]),
        );
        drop(held);
        unsafe { CoUninitialize() };
    }
}
