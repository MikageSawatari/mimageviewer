//! タグ更新のバックグラウンド worker。
//!
//! UI からの「タグ X を付与/削除」「すべてクリア」要求を受け取り、1 item ずつ
//! シリアルに `tags.db` を更新する。メディア本体 / XMP サイドカー / Tantivy
//! には通常タグ操作から書き込まない。

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};

/// Completion ownership travels with the job, independently of user Undo.
#[derive(Clone)]
pub struct AgentTagChange {
    pub(crate) controller: Arc<crate::agent_ipc::changes::ChangeController>,
    pub(crate) record_id: crate::agent_ipc::changes::ChangeRecordId,
    pub(crate) row_index: usize,
}

impl std::fmt::Debug for AgentTagChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentTagChange")
            .field("record_id", &self.record_id)
            .field("row_index", &self.row_index)
            .finish()
    }
}

impl AgentTagChange {
    pub(crate) fn complete(&self, result: &TagWriteResult) {
        use crate::agent_ipc::changes::{ChangeRowOutcome, ChangeRowResult};
        // Only the job carrying this exact owner may finish this row. Neither
        // display text nor a transaction from another call establishes ownership.
        if !result.agent.as_ref().is_some_and(|origin| {
            Arc::ptr_eq(&origin.controller, &self.controller)
                && origin.record_id == self.record_id
                && origin.row_index == self.row_index
        }) {
            return;
        }
        self.controller.update(self.record_id, |record| {
            let Some(row) = record.rows.get_mut(self.row_index) else {
                return;
            };
            if row.result != ChangeRowResult::Pending {
                return;
            }
            row.before = result.tags_before.join(", ");
            record.counts.queued = record.counts.queued.saturating_sub(1);
            match &result.result {
                Ok(action) => {
                    row.after = result.tags_after.join(", ");
                    if *action == TagAction::NoOp {
                        row.result = ChangeRowResult::Done(ChangeRowOutcome::Unchanged);
                        record.counts.unchanged += 1;
                    } else {
                        row.result = ChangeRowResult::Done(ChangeRowOutcome::Changed);
                        record.counts.changed += 1;
                    }
                }
                Err(error) => {
                    row.after = row.before.clone();
                    row.result = ChangeRowResult::Failed(error.clone());
                    record.counts.failed += 1;
                }
            }
            record.summary = format!("タグを変更 ({} 件)", record.counts.changed);
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagSidecarTarget {
    pub folder: PathBuf,
    pub rel_key: String,
}

pub fn sidecar_target_for_real_file(path: &std::path::Path) -> Option<TagSidecarTarget> {
    Some(TagSidecarTarget {
        folder: path.parent()?.to_path_buf(),
        // rel_key の導出式は sidecar.rs の正本を共有する (式が割れると同じ .dat 内で
        // タグだけキーが食い違う)。
        rel_key: crate::sidecar::real_file_rel_key(path)?,
    })
}

/// UI が worker に渡す操作。
#[derive(Debug, Clone)]
pub enum TagJobKind {
    /// 現在のタグ状態を worker が tags.db から読み出し、含まれていれば Remove、
    /// 含まれていなければ Add を実行する。単体操作や旧テスト用。
    Toggle(String),
    /// 指定タグを付与する。
    Add(String),
    /// 指定タグを削除する。
    Remove(String),
    /// A whole call's requested memberships, applied once per item.
    Delta {
        tags: Vec<String>,
        add: bool,
        agent: Option<AgentTagChange>,
    },
    /// mIV タグをすべて削除。
    ClearMiv,
    /// mIV タグを指定リストで完全置換する。Undo/Redo で「操作直前の状態」に
    /// 戻すために使う。Toggle の逆操作だと外部ツールでの書き換え後にズレるが、
    /// この置換ジョブなら mIV が記録した状態へ確実に戻せる。
    SetTags(Vec<String>),
    /// Suppress or restore the click-time terms without changing hand tags or their Undo.
    HideAuto {
        tags: Vec<String>,
    },
    RestoreAuto {
        tags: Vec<String>,
    },
    /// The English term and the display name captured when the user requested the copy.
    CopyAutoToManual {
        tags: Vec<(String, String)>,
    },
    /// One FIFO job owns the complete confirmed range.
    RemoveAutoRange {
        hold: Option<std::sync::Arc<crate::idle_prepare::owner::IdleHold>>,
        keys: Vec<String>,
    },
}

impl TagJobKind {
    fn auto_only(&self) -> bool {
        matches!(
            self,
            Self::HideAuto { .. } | Self::RestoreAuto { .. } | Self::RemoveAutoRange { .. }
        )
    }
}

#[derive(Debug, Clone)]
pub struct TagWriteJob {
    pub path: PathBuf,
    pub kind: TagJobKind,
    /// タグ用 sidecar のミラー先。フォルダタグや仮想ページなど、sidecar 対象外なら None。
    pub tag_sidecar: Option<TagSidecarTarget>,
    /// Undo entry を最終確定するための取引 ID。同じ user 操作 (1 トグル / 1 クリア) で
    /// 投入された全ジョブは同じ tx_id を共有し、UI 側の `pending_tag_undos` で
    /// 集計される。0 なら Undo 確定不要 (例: Undo/Redo 由来の SetTags ジョブ自体)。
    pub tx_id: u64,
}

/// `Toggle` / `ClearMiv` / `SetTags` が実際に何をしたかを UI に返すためのラベル。
/// 完了トーストで「付与 / 削除」の実際値を見せるのに使う。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagAction {
    /// Toggle: タグを追加した (Add 経路に解決された)。
    Added,
    /// Toggle: タグを削除した (Remove 経路に解決された)。
    Removed,
    /// ClearMiv: `#` 始まりの要素をまとめて削除した (1 件以上の削除が発生)。
    Cleared,
    /// SetTags: Undo/Redo による状態復元で tags.db のタグ一覧を置き換えた。
    Restored,
    /// 実質変化なし (clear した時に元々空だったケース等)。
    NoOp,
}

#[derive(Debug, Clone)]
pub struct TagWriteResult {
    pub agent: Option<AgentTagChange>,
    pub path: PathBuf,
    /// 成功時に UI スレッドで sidecar へミラーするため、投入時の座標をそのまま返す。
    pub tag_sidecar: Option<TagSidecarTarget>,
    pub result: Result<TagAction, String>,
    /// 更新**直前**の mIV タグ一覧。
    /// Undo entry の `before` を確定させるために使う — UI 側の予測 (= tags_cache)
    /// が stale になっていた場合でも、worker が読んだ DB 状態から Undo を組み立てる。
    /// 失敗時も worker が op を解決するために読み取った値をそのまま入れる。
    pub tags_before: Vec<String>,
    /// 更新後の mIV タグ一覧 (成功時のみ意味あり、失敗時は空)。
    /// UI 側はこれを `tags_cache` に直接書き戻すことでグリッドバッジを即時反映する。
    pub tags_after: Vec<String>,
    /// 投入時のトランザクション ID をエコーバック。`TagWriteJob::tx_id` 参照。
    pub tx_id: u64,
}

/// Automatic-only completions cannot enter hand-cache, sidecar or Undo adoption.
#[derive(Debug, Clone)]
pub(crate) struct AutoTagWriteResult {
    pub changed_keys: Vec<String>,
    pub removal: bool,
    pub result: Result<usize, String>,
}

pub struct TagWriteHandle {
    job_tx: Sender<TagWriteJob>,
    result_rx: Receiver<TagWriteResult>,
    auto_result_rx: Receiver<AutoTagWriteResult>,
    pub total: Arc<AtomicUsize>,
    /// Origin partition for the existing user-only completion toast slot.
    user_total: AtomicUsize,
    pub done: Arc<AtomicUsize>,
    pub failures: Arc<AtomicUsize>,
    /// 旧 FTS 反映時代の互換フィールド。tags.db 専用化後は常に 0。
    pub pending_in_writer: Arc<AtomicUsize>,
    _thread: Option<std::thread::JoinHandle<()>>,
    shutdown: Arc<AtomicBool>,
    /// 明示メタ情報importがWALからrollback journalへ切り替える間、接続を解放する要求。
    release_db_requested: Arc<AtomicBool>,
    /// workerが`TagsDb`をdropし、解放要求中のジョブ処理を停止したことを示すACK。
    db_released: Arc<AtomicBool>,
}

/// Exercises publication and the later done counter as separate worker steps.
#[cfg(test)]
pub(crate) struct TagWriteTestDriver {
    jobs: Receiver<TagWriteJob>,
    results: Sender<TagWriteResult>,
    auto_results: Sender<AutoTagWriteResult>,
    done: Arc<AtomicUsize>,
    failures: Arc<AtomicUsize>,
}

#[cfg(test)]
impl TagWriteTestDriver {
    pub(crate) fn recv_job(&self) -> TagWriteJob {
        self.jobs.try_recv().expect("submitted tag job")
    }

    pub(crate) fn publish_result(&self, result: TagWriteResult) {
        if result.result.is_err() {
            self.failures.fetch_add(1, Ordering::Relaxed);
        }
        self.results.send(result).unwrap();
    }

    pub(crate) fn publish_auto_result(&self, result: AutoTagWriteResult) {
        self.auto_results.send(result).unwrap();
    }

    pub(crate) fn finish_job(&self) {
        self.done.fetch_add(1, Ordering::Release);
    }
}

impl TagWriteHandle {
    #[cfg(test)]
    pub(crate) fn db_release_requested_for_test(&self) -> bool {
        self.release_db_requested.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn acknowledge_db_release_for_test(&self) {
        assert!(self.db_release_requested_for_test());
        self.db_released.store(true, Ordering::Release);
    }

    #[cfg(test)]
    pub(crate) fn controlled_for_test() -> (Self, TagWriteTestDriver) {
        let (job_tx, jobs) = unbounded();
        let (results, result_rx) = unbounded();
        let (auto_results, auto_result_rx) = unbounded();
        let done = Arc::new(AtomicUsize::new(0));
        let failures = Arc::new(AtomicUsize::new(0));
        let driver = TagWriteTestDriver {
            jobs,
            results,
            auto_results,
            done: done.clone(),
            failures: failures.clone(),
        };
        (
            Self {
                job_tx,
                result_rx,
                auto_result_rx,
                total: Arc::new(AtomicUsize::new(0)),
                user_total: AtomicUsize::new(0),
                done,
                failures,
                pending_in_writer: Arc::new(AtomicUsize::new(0)),
                _thread: None,
                shutdown: Arc::new(AtomicBool::new(false)),
                release_db_requested: Arc::new(AtomicBool::new(false)),
                db_released: Arc::new(AtomicBool::new(false)),
            },
            driver,
        )
    }

    /// A deterministic published-but-unadopted result for real UI admission
    /// tests. No worker thread or timing window is involved.
    #[cfg(test)]
    pub(crate) fn completed_unadopted_for_test(result: TagWriteResult) -> Self {
        let (job_tx, _job_rx) = unbounded();
        let (result_tx, result_rx) = unbounded();
        let (_auto_result_tx, auto_result_rx) = unbounded();
        let user_total = usize::from(result.agent.is_none());
        let failures = usize::from(result.result.is_err());
        result_tx.send(result).unwrap();
        Self {
            job_tx,
            result_rx,
            auto_result_rx,
            total: Arc::new(AtomicUsize::new(1)),
            user_total: AtomicUsize::new(user_total),
            done: Arc::new(AtomicUsize::new(1)),
            failures: Arc::new(AtomicUsize::new(failures)),
            pending_in_writer: Arc::new(AtomicUsize::new(0)),
            _thread: None,
            shutdown: Arc::new(AtomicBool::new(false)),
            release_db_requested: Arc::new(AtomicBool::new(false)),
            db_released: Arc::new(AtomicBool::new(false)),
        }
    }

    /// worker スレッドを起動する。
    pub fn spawn() -> Self {
        let (job_tx, job_rx) = unbounded::<TagWriteJob>();
        let (result_tx, result_rx) = unbounded::<TagWriteResult>();
        let (auto_result_tx, auto_result_rx) = unbounded::<AutoTagWriteResult>();
        let total = Arc::new(AtomicUsize::new(0));
        let done = Arc::new(AtomicUsize::new(0));
        let failures = Arc::new(AtomicUsize::new(0));
        let pending_in_writer = Arc::new(AtomicUsize::new(0));
        let shutdown = Arc::new(AtomicBool::new(false));
        let release_db_requested = Arc::new(AtomicBool::new(false));
        let db_released = Arc::new(AtomicBool::new(false));

        let w_done = done.clone();
        let w_failures = failures.clone();
        let w_pending = pending_in_writer.clone();
        let w_shutdown = shutdown.clone();
        let w_release_db_requested = release_db_requested.clone();
        let w_db_released = db_released.clone();
        #[cfg(test)]
        let test_epochs = crate::page_edit_write_epoch::TestEpochScope::capture();
        let handle = std::thread::Builder::new()
            .name("tag-write-worker".into())
            .spawn(move || {
                #[cfg(test)]
                let _epochs = test_epochs.map(crate::page_edit_write_epoch::TestEpochScope::enter);
                #[cfg(test)]
                let _global_repaint = test_epochs.is_none().then(|| {
                    crate::page_edit_write_epoch::TestProcessGlobalEpochRead::for_reason(
                        "an unscoped tag writer uses the process-wide completion repaint context",
                    )
                });
                run_worker(
                    &job_rx,
                    &result_tx,
                    &auto_result_tx,
                    &w_done,
                    &w_failures,
                    &w_pending,
                    &w_shutdown,
                    &w_release_db_requested,
                    &w_db_released,
                );
            })
            .expect("tag-write-worker spawn");

        Self {
            job_tx,
            result_rx,
            auto_result_rx,
            total,
            user_total: AtomicUsize::new(0),
            done,
            failures,
            pending_in_writer,
            _thread: Some(handle),
            shutdown,
            release_db_requested,
            db_released,
        }
    }

    pub fn submit(&self, job: TagWriteJob) {
        if !job.kind.auto_only() && !matches!(&job.kind, TagJobKind::Delta { agent: Some(_), .. }) {
            self.user_total.fetch_add(1, Ordering::Relaxed);
        }
        self.total.fetch_add(1, Ordering::Relaxed);
        let _ = self.job_tx.send(job);
    }

    pub fn try_recv_result(&self) -> Option<TagWriteResult> {
        self.result_rx.try_recv().ok()
    }

    pub(crate) fn try_recv_auto_result(&self) -> Option<AutoTagWriteResult> {
        self.auto_result_rx.try_recv().ok()
    }

    /// tags.db 更新が完了するまで busy を維持する。
    /// `pending_in_writer` は旧 FTS 反映時代の互換値で、通常は 0。
    pub fn is_busy(&self) -> bool {
        self.total.load(Ordering::Relaxed) != self.done.load(Ordering::Acquire)
            || self.pending_in_writer.load(Ordering::Relaxed) > 0
    }

    /// 直前バッチが **UI (完了 poll) に消費される**まで true。
    /// worker の書き込み完了後も、`total` は結果をすべて採用した完了 poll の
    /// `reset_counters_if_idle` まで残る。
    /// 「前バッチがまだ完了トーストとして集計されていないか」の判定はこちらを使う。
    pub fn has_unconsumed_batch(&self) -> bool {
        self.is_busy() || self.total.load(Ordering::Relaxed) > 0
    }

    pub fn has_unconsumed_user_batch(&self) -> bool {
        self.user_total.load(Ordering::Relaxed) > 0
    }

    pub fn reset_counters_if_idle(&self) {
        if self.is_complete_and_drained() {
            self.total.store(0, Ordering::Relaxed);
            self.user_total.store(0, Ordering::Relaxed);
            self.done.store(0, Ordering::Relaxed);
            self.failures.store(0, Ordering::Relaxed);
        }
    }

    /// Result publication precedes `done`; all results must also be adopted
    /// before retiring the batch, even if publication raced the drain loop.
    pub fn is_complete_and_drained(&self) -> bool {
        !self.is_busy() && self.result_rx.is_empty() && self.auto_result_rx.is_empty()
    }

    /// 明示メタ情報importに備えて、workerが保持する`tags.db`接続の解放を要求する。
    pub fn request_db_release(&self) {
        self.db_released.store(false, Ordering::Release);
        self.release_db_requested.store(true, Ordering::Release);
    }

    /// 接続をdropし、解放要求中のジョブを保留していることをworkerがACKしたか。
    pub fn db_released(&self) -> bool {
        self.db_released.load(Ordering::Acquire)
    }

    /// import終了後にジョブ処理を再開する。DB接続は次のジョブ直前に遅延再openする。
    pub fn resume_db(&self) {
        self.release_db_requested.store(false, Ordering::Release);
    }
}

impl Drop for TagWriteHandle {
    fn drop(&mut self) {
        // on_exit → App::drop → ここの流れで、worker が在庫ジョブを drain し切るのを待つ。
        // 終了直前にキューされた tags.db 更新を失わないため、rating worker と同じく join する。
        self.shutdown.store(true, Ordering::Release);
        if let Some(thread) = self._thread.take() {
            let _ = thread.join();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_worker(
    job_rx: &Receiver<TagWriteJob>,
    result_tx: &Sender<TagWriteResult>,
    auto_result_tx: &Sender<AutoTagWriteResult>,
    done: &Arc<AtomicUsize>,
    failures: &Arc<AtomicUsize>,
    pending_in_writer: &Arc<AtomicUsize>,
    shutdown: &Arc<AtomicBool>,
    release_db_requested: &Arc<AtomicBool>,
    db_released: &Arc<AtomicBool>,
) {
    let mut db = match crate::tags_db::TagsDb::open() {
        Ok(db) => Some(db),
        Err(e) => {
            crate::logger::log(format!("tag_write_worker: tags.db open failed: {e}"));
            None
        }
    };
    let mut paused_jobs = VecDeque::new();

    loop {
        let shutting_down = shutdown.load(Ordering::Acquire);

        // shutdown時は解放要求よりqueue drainを優先する。通常時の解放要求中は接続を
        // dropしてACKし、到着したjobをローカルqueueへ退避するだけで処理も破棄もしない。
        if !shutting_down && release_db_requested.load(Ordering::Acquire) {
            if db.take().is_some() {
                crate::logger::log("tag_write_worker: released tags.db for metadata import");
            }
            db_released.store(true, Ordering::Release);
            match job_rx.recv_timeout(Duration::from_millis(200)) {
                Ok(job) => paused_jobs.push_back(job),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            }
            continue;
        }
        db_released.store(false, Ordering::Release);
        if shutting_down && paused_jobs.is_empty() && job_rx.is_empty() {
            break;
        }
        let job = match paused_jobs.pop_front() {
            Some(job) => job,
            None => match job_rx.recv_timeout(Duration::from_millis(200)) {
                Ok(job) => job,
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            },
        };
        // 通常recv_timeout中に解放要求が立ち、その直後のjobで待機解除された場合も、
        // 要求中の処理へ進めず元の順序位置へ戻す。次loopで接続drop + ACKへ入る。
        if !shutdown.load(Ordering::Acquire) && release_db_requested.load(Ordering::Acquire) {
            paused_jobs.push_front(job);
            continue;
        }

        // spawn 時の open が一時要因 (AV スキャン / 他プロセスのファイルロック) で
        // 失敗していても、セッション中ずっと全タグ操作を失敗させない —
        // ジョブごとに再 open を試みる (worker は初回タグ操作時に 1 度だけ spawn
        // されるため、ここで回復しないと再起動以外に復旧手段が無い)。
        if db.is_none() {
            match crate::tags_db::TagsDb::open() {
                Ok(reopened) => {
                    crate::logger::log("tag_write_worker: tags.db reopened after earlier failure");
                    db = Some(reopened);
                }
                Err(e) => {
                    crate::logger::log(format!("tag_write_worker: tags.db reopen failed: {e}"));
                }
            }
        }
        if job.kind.auto_only() {
            let result = match db.as_mut() {
                Some(db) => process_auto_job(&job, db),
                None => AutoTagWriteResult {
                    changed_keys: Vec::new(),
                    removal: matches!(&job.kind, TagJobKind::RemoveAutoRange { .. }),
                    result: Err("tags.db を開けませんでした".into()),
                },
            };
            drop(job);
            publish_auto_completion(auto_result_tx, done, result);
            continue;
        }
        let (res, tags_before, tags_after) = match db.as_mut() {
            Some(db) => process_job(&job, db),
            None => (
                Err("tags.db を開けませんでした".to_string()),
                Vec::new(),
                Vec::new(),
            ),
        };
        if res.is_err() {
            failures.fetch_add(1, Ordering::Relaxed);
        }
        pending_in_writer.store(0, Ordering::Relaxed);

        let _ = result_tx.send(TagWriteResult {
            agent: match &job.kind {
                TagJobKind::Delta { agent, .. } => agent.clone(),
                _ => None,
            },
            path: job.path.clone(),
            tag_sidecar: job.tag_sidecar.clone(),
            result: res.map_err(|e| e.to_string()),
            tags_before,
            tags_after,
            tx_id: job.tx_id,
        });
        done.fetch_add(1, Ordering::Release);
    }
    pending_in_writer.store(0, Ordering::Relaxed);
}

fn publish_auto_completion(
    results: &Sender<AutoTagWriteResult>,
    done: &AtomicUsize,
    result: AutoTagWriteResult,
) {
    let _ = results.send(result);
    done.fetch_add(1, Ordering::Release);
    // A write-epoch wake may precede result publication. Completion must wake
    // ROOT after both the channel and done counter are visible, even on no-op/error.
    if let Some(ctx) = crate::auto_tags::AUTO_TAG_WRITES.repaint_context() {
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

/// ジョブを 1 件処理する。戻り値は:
/// - `Result<TagAction, String>`: UI 側トースト用の結果ラベル
/// - `Vec<String>` tags_before: 更新直前の mIV タグ一覧 (Undo entry の `before` に使う)
/// - `Vec<String>` tags_after: 更新後の mIV タグ一覧 (エラー時は空)。
fn process_job(
    job: &TagWriteJob,
    db: &mut crate::tags_db::TagsDb,
) -> (Result<TagAction, String>, Vec<String>, Vec<String>) {
    let path_disp = job.path.display();
    let item_key = crate::tags_db::item_key_for_path(&job.path);
    let tags_before = db.display_tags_for_item(&item_key);

    let result = match &job.kind {
        TagJobKind::Toggle(name) => {
            let with_hash = crate::tags_db::format_display_tag(name);
            crate::logger::log(format!("[TAG] worker: toggle {with_hash:?} | {path_disp}"));
            db.toggle_item_tag(&item_key, name)
                .map(|(outcome, _before, after)| {
                    let action = match outcome {
                        crate::tags_db::TagToggleOutcome::Added => TagAction::Added,
                        crate::tags_db::TagToggleOutcome::Removed => TagAction::Removed,
                        crate::tags_db::TagToggleOutcome::NoOp => TagAction::NoOp,
                    };
                    (action, after)
                })
        }
        TagJobKind::Add(name) => db
            .apply_item_tag_delta(&item_key, std::slice::from_ref(name), true)
            .map(|after| {
                let action = if after == tags_before {
                    TagAction::NoOp
                } else {
                    TagAction::Added
                };
                (action, after)
            }),
        TagJobKind::Remove(name) => db
            .apply_item_tag_delta(&item_key, std::slice::from_ref(name), false)
            .map(|after| {
                let action = if after == tags_before {
                    TagAction::NoOp
                } else {
                    TagAction::Removed
                };
                (action, after)
            }),
        TagJobKind::Delta { tags, add, .. } => {
            db.apply_item_tag_delta(&item_key, tags, *add).map(|after| {
                let action = if after == tags_before {
                    TagAction::NoOp
                } else if *add {
                    TagAction::Added
                } else {
                    TagAction::Removed
                };
                (action, after)
            })
        }
        TagJobKind::CopyAutoToManual { tags } => {
            db.auto_tag_copy_names(&item_key, tags).and_then(|names| {
                // An empty copy is a hand-tag NoOp, but must not create tag_item_state
                // or publish a hand-layer write when a preceding range removed the source.
                if names.is_empty() {
                    Ok((TagAction::NoOp, tags_before.clone()))
                } else {
                    db.apply_item_tag_delta(&item_key, &names, true)
                        .map(|after| {
                            let action = if after == tags_before {
                                TagAction::NoOp
                            } else {
                                TagAction::Added
                            };
                            (action, after)
                        })
                }
            })
        }
        TagJobKind::HideAuto { .. }
        | TagJobKind::RestoreAuto { .. }
        | TagJobKind::RemoveAutoRange { .. } => {
            unreachable!("automatic-only jobs use their own result type")
        }
        TagJobKind::ClearMiv => {
            crate::logger::log(format!("[TAG] worker: clear mIV tags | {path_disp}"));
            db.clear_item_tags(&item_key)
                .map(|(changed, _before, after)| {
                    (
                        if changed {
                            TagAction::Cleared
                        } else {
                            TagAction::NoOp
                        },
                        after,
                    )
                })
        }
        TagJobKind::SetTags(target) => {
            // SetTags は Undo/Redo 経路でしか使わないので、DB が既に target に
            // 一致していても `Restored` を返す。`NoOp` を返すと
            // tag_ops の `format_completion_toast` で「mIV タグをクリア」誤表示になるため。
            crate::logger::log(format!(
                "[TAG] worker: SetTags current={tags_before:?} target={target:?} | {path_disp}"
            ));
            db.set_item_tags(
                &item_key,
                target
                    .iter()
                    .map(|tag| crate::tags_db::strip_display_hash(tag)),
                crate::tags_db::source::EDIT,
            )
            .map(|after| (TagAction::Restored, after))
        }
    };

    match result {
        Ok((action, tags_after)) => {
            crate::logger::log(format!(
                "[TAG] worker: tags.db update OK, tags_after={tags_after:?} | {path_disp}"
            ));
            (Ok(action), tags_before, tags_after)
        }
        Err(e) => {
            crate::logger::log(format!(
                "[TAG] worker: tags.db update FAILED ({e}) | {path_disp}"
            ));
            (Err(e.to_string()), tags_before, Vec::new())
        }
    }
}

fn process_auto_job(job: &TagWriteJob, db: &mut crate::tags_db::TagsDb) -> AutoTagWriteResult {
    let removal = matches!(&job.kind, TagJobKind::RemoveAutoRange { .. });
    let result = match &job.kind {
        TagJobKind::HideAuto { tags } | TagJobKind::RestoreAuto { tags } => {
            let item_key = crate::tags_db::item_key_for_path(&job.path);
            db.set_auto_tags_hidden(
                &item_key,
                tags,
                matches!(&job.kind, TagJobKind::HideAuto { .. }),
            )
            .map(|changed| if changed { vec![item_key] } else { Vec::new() })
        }
        TagJobKind::RemoveAutoRange { keys, hold } => {
            let result = db.remove_auto_tag_keys(keys);
            if result.as_ref().is_ok_and(|keys| !keys.is_empty()) {
                if let Some(hold) = hold {
                    hold.invalidate_kinds(crate::idle_prepare::decision::KindSet::one(
                        crate::idle_prepare::decision::Kind::AutoTag,
                    ));
                }
            }
            result
        }
        _ => unreachable!("hand-tag jobs use the hand-tag result type"),
    };
    match result {
        Ok(changed_keys) => AutoTagWriteResult {
            result: Ok(changed_keys.len()),
            changed_keys,
            removal,
        },
        Err(error) => {
            crate::logger::log(format!("[AUTO_TAG] interactive write failed: {error}"));
            AutoTagWriteResult {
                changed_keys: Vec::new(),
                removal,
                result: Err(error.to_string()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_prepare_auto_tag_removal_invalidates_only_committed_changes() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&dir.path().join("tags.db")).unwrap();
        seed_auto_tags(&db, "fiction.png");
        for (key, changed) in [("missing.png", false), ("fiction.png", true)] {
            let mut app = crate::app::setup_app_for_test();
            let (release, exit) = app.start_blocked_idle_prepare_for_test();
            let owner = &app.idle_prepare.owner;
            let job = auto_job(
                std::path::Path::new(key),
                TagJobKind::RemoveAutoRange {
                    keys: vec![key.into()],
                    hold: Some(std::sync::Arc::new(owner.hold())),
                },
            );
            assert!(!owner.auto_tag_reset_pending_for_test());
            assert!(!owner.reset_pending_for_test());
            // The count phase already waited before the FIFO job was submitted.
            owner.stop();
            release.send(()).unwrap();
            exit.recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            assert_eq!(
                process_auto_job(&job, &mut db).result.unwrap(),
                if changed { 1 } else { 0 }
            );
            assert_eq!(owner.auto_tag_reset_pending_for_test(), changed);
            assert!(!owner.reset_pending_for_test());
            drop(job);
            assert_eq!(owner.hold_count_for_test(), 0);
        }
    }

    fn seed_auto_tags(db: &crate::tags_db::TagsDb, key: &str) {
        db.connection().execute(
            "INSERT INTO auto_tag_items (item_key, run_id, model_id, vocab_version, score_floor,
             rating_general, rating_sensitive, rating_questionable, rating_explicit, created_at)
             VALUES (?1, 1, 'model', 'vocab', 0.2, 0.9, 0.1, 0.0, 0.0, 42)", [key],
        ).unwrap();
        for tag in ["long_hair", "blue_eyes"] {
            crate::auto_tag_store::test_insert_tag(db.connection(), &key, tag, "general", 0.8)
                .unwrap();
        }
    }

    fn auto_job(path: &std::path::Path, kind: TagJobKind) -> TagWriteJob {
        TagWriteJob {
            path: path.to_owned(),
            kind,
            tag_sidecar: None,
            tx_id: 7,
        }
    }

    #[test]
    fn auto_tag_multi_hide_restore_counts_changed_items_and_stale_range_hide_is_noop() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();
        let image = temp.path().join("image.png");
        let book = temp.path().join("book.zip");
        let image_key = crate::tags_db::item_key_for_path(&image);
        let book_key = crate::tags_db::item_key_for_path(&book);
        for key in [&image_key, &book_key] {
            seed_auto_tags(&db, key);
            db.apply_item_tag_delta(key, &["manual".into()], true)
                .unwrap();
        }
        let manual = crate::tags_db::TAG_WRITES.sample();
        let tags = vec!["long_hair".into(), "blue_eyes".into(), "missing".into()];
        for path in [&image, &book] {
            let key = crate::tags_db::item_key_for_path(path);
            let other_key = if key == image_key {
                &book_key
            } else {
                &image_key
            };
            for hidden in [true, false] {
                let job = auto_job(
                    path,
                    if hidden {
                        TagJobKind::HideAuto { tags: tags.clone() }
                    } else {
                        TagJobKind::RestoreAuto { tags: tags.clone() }
                    },
                );
                let before = crate::auto_tags::AUTO_TAG_WRITES.sample();
                let changed = process_auto_job(&job, &mut db);
                assert_eq!(changed.result, Ok(1));
                assert_eq!(changed.changed_keys, [key.clone()]);
                assert!(!changed.removal);
                assert_eq!(
                    crate::auto_tags::AUTO_TAG_WRITES.sample().completed_writes,
                    before.completed_writes + 1
                );
                assert_eq!(
                    db.auto_tag_copy_names(
                        &key,
                        &[
                            ("long_hair".into(), "a".into()),
                            ("blue_eyes".into(), "b".into())
                        ]
                    )
                    .unwrap()
                    .len(),
                    if hidden { 0 } else { 2 }
                );
                assert_eq!(
                    db.connection()
                        .query_row(
                            "SELECT COUNT(*) FROM auto_tag_hidden WHERE item_key = ?1",
                            [other_key],
                            |row| row.get::<_, usize>(0)
                        )
                        .unwrap(),
                    0
                );
                let noop = process_auto_job(&job, &mut db);
                assert_eq!(noop.result, Ok(0));
                assert!(noop.changed_keys.is_empty());
                assert_eq!(crate::tags_db::TAG_WRITES.sample(), manual);
                assert_eq!(db.display_tags_for_item(&key), ["#manual"]);
            }
        }
        let removed = process_auto_job(
            &auto_job(
                &image,
                TagJobKind::RemoveAutoRange {
                    hold: None,
                    keys: vec![image_key.clone()],
                },
            ),
            &mut db,
        );
        assert_eq!(removed.result, Ok(1));
        let stale = process_auto_job(&auto_job(&image, TagJobKind::HideAuto { tags }), &mut db);
        assert_eq!(stale.result, Ok(0));
        assert!(stale.changed_keys.is_empty());
        assert_eq!(
            db.connection()
                .query_row("SELECT COUNT(*) FROM auto_tag_hidden", [], |row| row
                    .get::<_, usize>(0))
                .unwrap(),
            0
        );
        assert_eq!(db.count_auto_tag_items(&[book_key]).unwrap(), 1);
        assert_eq!(crate::tags_db::TAG_WRITES.sample(), manual);
    }

    #[test]
    fn auto_tag_group_copy_keeps_representative_spelling_when_either_member_was_hidden() {
        // The panel has collapsed dictionary names ABC / abc and captured ABC for both.
        for hidden in [None, Some("long_hair"), Some("blue_eyes")] {
            let temp = tempfile::tempdir().unwrap();
            let mut db = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();
            let path = temp.path().join("image.png");
            let key = crate::tags_db::item_key_for_path(&path);
            seed_auto_tags(&db, &key);
            let request = auto_job(
                &path,
                TagJobKind::CopyAutoToManual {
                    tags: vec![
                        ("long_hair".into(), "ABC".into()),
                        ("blue_eyes".into(), "ABC".into()),
                    ],
                },
            );
            if let Some(tag) = hidden {
                assert_eq!(
                    process_auto_job(
                        &auto_job(
                            &path,
                            TagJobKind::HideAuto {
                                tags: vec![tag.into()]
                            }
                        ),
                        &mut db
                    )
                    .result,
                    Ok(1)
                );
            }
            let copied = process_job(&request, &mut db);
            assert_eq!(copied.0, Ok(TagAction::Added));
            assert!(copied.1.is_empty());
            assert_eq!(copied.2, ["#ABC"]);
            assert_eq!(db.get_item_tags(&key).len(), 1);
            assert_eq!(db.count_auto_tag_items(&[key]).unwrap(), 1);
        }
    }

    #[test]
    fn auto_tag_hide_restore_copy_preserve_layer_generations_and_requested_names() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();
        let path = temp.path().join("image.png");
        let key = crate::tags_db::item_key_for_path(&path);
        seed_auto_tags(&db, &key);
        db.apply_item_tag_delta(&key, &["existing".into()], true)
            .unwrap();
        let manual = crate::tags_db::TAG_WRITES.sample();
        let automatic = crate::auto_tags::AUTO_TAG_WRITES.sample();
        let hidden = process_auto_job(
            &auto_job(
                &path,
                TagJobKind::HideAuto {
                    tags: vec!["long_hair".into()],
                },
            ),
            &mut db,
        );
        assert_eq!(hidden.changed_keys, [key.clone()]);
        assert!(!hidden.removal);
        assert_eq!(crate::tags_db::TAG_WRITES.sample(), manual);
        assert_ne!(crate::auto_tags::AUTO_TAG_WRITES.sample(), automatic);
        let requested = vec![
            ("long_hair".into(), "長い髪".into()),
            ("blue_eyes".into(), "要求時の青い目".into()),
            ("missing".into(), "不在".into()),
        ];
        let copy = process_job(
            &auto_job(
                &path,
                TagJobKind::CopyAutoToManual {
                    tags: requested.clone(),
                },
            ),
            &mut db,
        );
        assert_eq!(copy.0, Ok(TagAction::Added));
        assert_eq!(copy.1, ["#existing"]);
        assert!(copy.2.contains(&"#要求時の青い目".into()));
        assert!(!copy.2.contains(&"#長い髪".into()));
        assert!(!copy.2.contains(&"#不在".into()));
        assert_ne!(crate::tags_db::TAG_WRITES.sample(), manual);
        let manual = crate::tags_db::TAG_WRITES.sample();
        let restored = process_auto_job(
            &auto_job(
                &path,
                TagJobKind::RestoreAuto {
                    tags: vec!["long_hair".into()],
                },
            ),
            &mut db,
        );
        assert_eq!(restored.result, Ok(1));
        assert_eq!(crate::tags_db::TAG_WRITES.sample(), manual);
        assert_eq!(
            process_job(
                &auto_job(&path, TagJobKind::CopyAutoToManual { tags: requested }),
                &mut db
            )
            .0,
            Ok(TagAction::Added)
        );
        let tags = db.display_tags_for_item(&key);
        assert!(tags.contains(&"#長い髪".into()));
        assert!(tags.contains(&"#existing".into()));
    }

    #[test]
    fn auto_tag_fifo_copy_and_remove_execute_in_submission_order() {
        for copy_first in [true, false] {
            let _data_dir = crate::data_dir::TestDataDirGuard::new();
            let path = crate::data_dir::get().join("fifo.png");
            let key = crate::tags_db::item_key_for_path(&path);
            let db = crate::tags_db::TagsDb::open().unwrap();
            seed_auto_tags(&db, &key);
            drop(db);
            let handle = TagWriteHandle::spawn();
            let copy = auto_job(
                &path,
                TagJobKind::CopyAutoToManual {
                    tags: vec![("long_hair".into(), "長い髪".into())],
                },
            );
            let remove = auto_job(
                &path,
                TagJobKind::RemoveAutoRange {
                    hold: None,
                    keys: vec![key.clone()],
                },
            );
            if copy_first {
                handle.submit(copy);
                handle.submit(remove);
            } else {
                handle.submit(remove);
                handle.submit(copy);
            }
            let copied = wait_for_result(&handle, Duration::from_secs(5));
            assert_eq!(
                copied.result,
                Ok(if copy_first {
                    TagAction::Added
                } else {
                    TagAction::NoOp
                })
            );
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let removed = loop {
                if let Some(result) = handle.try_recv_auto_result() {
                    break result;
                }
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            };
            assert!(removed.removal);
            assert_eq!(removed.result, Ok(1));
            let db = crate::tags_db::TagsDb::open().unwrap();
            assert_eq!(
                db.display_tags_for_item(&key),
                if copy_first {
                    vec!["#長い髪".to_string()]
                } else {
                    vec![]
                }
            );
            assert_eq!(db.count_auto_tag_items(&[key]).unwrap(), 0);
        }
    }

    #[test]
    fn auto_tag_results_keep_writer_pending_without_joining_user_completion() {
        let (handle, driver) = TagWriteHandle::controlled_for_test();
        handle.submit(auto_job(
            std::path::Path::new("one.png"),
            TagJobKind::HideAuto {
                tags: vec!["long_hair".into(), "blue_eyes".into()],
            },
        ));
        let job = driver.recv_job();
        assert!(matches!(job.kind, TagJobKind::HideAuto { tags } if tags.len() == 2));
        assert_eq!(handle.total.load(Ordering::Relaxed), 1);
        assert_eq!(handle.done.load(Ordering::Relaxed), 0);
        assert!(handle.has_unconsumed_batch());
        assert!(!handle.has_unconsumed_user_batch());
        driver.publish_auto_result(AutoTagWriteResult {
            changed_keys: vec!["one.png".into()],
            removal: false,
            result: Ok(1),
        });
        driver.finish_job();
        assert_eq!(handle.total.load(Ordering::Relaxed), 1);
        assert_eq!(handle.done.load(Ordering::Acquire), 1);
        assert!(!handle.is_busy());
        assert!(!handle.is_complete_and_drained());
        handle.reset_counters_if_idle();
        assert!(handle.has_unconsumed_batch());
        assert!(handle.try_recv_result().is_none());
        assert!(handle.try_recv_auto_result().is_some());
        assert!(handle.is_complete_and_drained());
        handle.reset_counters_if_idle();
        assert!(!handle.has_unconsumed_batch());
    }

    #[test]
    fn auto_tag_completion_wakes_root_after_result_and_done_for_changed_noop_and_failure() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        for outcome in [Ok(1), Ok(0), Err("write failed".to_owned())] {
            let ctx = egui::Context::default();
            let (tx, rx) = unbounded();
            let done = Arc::new(AtomicUsize::new(0));
            let wakes = Arc::new(AtomicUsize::new(0));
            let observed_done = done.clone();
            let observed_results = rx.clone();
            let observed_wakes = wakes.clone();
            ctx.set_request_repaint_callback(move |info| {
                assert_eq!(info.viewport_id, egui::ViewportId::ROOT);
                assert_eq!(observed_done.load(Ordering::Acquire), 1);
                assert!(
                    !observed_results.is_empty(),
                    "the result must be published before the completion wake"
                );
                observed_wakes.fetch_add(1, Ordering::SeqCst);
            });
            crate::auto_tags::AUTO_TAG_WRITES.register_repaint_context(&ctx);
            publish_auto_completion(
                &tx,
                &done,
                AutoTagWriteResult {
                    changed_keys: if outcome == Ok(1) {
                        vec!["changed".into()]
                    } else {
                        Vec::new()
                    },
                    removal: true,
                    result: outcome.clone(),
                },
            );
            assert!(wakes.load(Ordering::SeqCst) > 0);
            assert_eq!(rx.try_recv().unwrap().result, outcome);
        }
    }

    #[test]
    fn agent_completion_requires_its_typed_owner_and_finishes_pending_once() {
        use crate::agent_ipc::changes::{
            ChangeController, ChangeCounts, ChangeRecord, ChangeRow, ChangeRowOutcome,
            ChangeRowResult,
        };
        let controller = ChangeController::new();
        let publish = |controller: &Arc<ChangeController>| {
            controller.publish(ChangeRecord {
                id: Default::default(),
                at: std::time::SystemTime::UNIX_EPOCH,
                client_name: "typed completion fixture".into(),
                tool: "add_tags".into(),
                collection: None,
                counts: ChangeCounts {
                    queued: 1,
                    ..Default::default()
                },
                summary: String::new(),
                rows: vec![ChangeRow {
                    item: "page.png".into(),
                    ..Default::default()
                }],
                notice: String::new(),
            })
        };
        let id = publish(&controller);
        let other_id = publish(&controller);
        let owner = AgentTagChange {
            controller: controller.clone(),
            record_id: id,
            row_index: 0,
        };
        let mut result = TagWriteResult {
            agent: Some(owner.clone()),
            path: "page.png".into(),
            tag_sidecar: None,
            result: Ok(TagAction::Added),
            tags_before: vec!["#old".into()],
            tags_after: vec!["#new".into()],
            tx_id: 7,
        };
        let foreign = ChangeController::new();
        let foreign_id = publish(&foreign);
        for wrong_owner in [
            AgentTagChange {
                controller: controller.clone(),
                record_id: other_id,
                row_index: 0,
            },
            AgentTagChange {
                controller: controller.clone(),
                record_id: id,
                row_index: 1,
            },
            AgentTagChange {
                controller: foreign,
                record_id: foreign_id,
                row_index: 0,
            },
        ] {
            wrong_owner.complete(&result);
        }
        result.agent = None;
        owner.complete(&result);
        assert!(
            controller
                .records()
                .lock()
                .unwrap()
                .entries()
                .iter()
                .all(|record| record.counts.queued == 1)
        );
        result.agent = Some(owner.clone());
        owner.complete(&result);
        result.result = Err("a duplicate must not replace success".into());
        owner.complete(&result);
        let records = controller.records();
        let records = records.lock().unwrap();
        let record = records
            .entries()
            .iter()
            .find(|record| record.id == id)
            .unwrap();
        assert_eq!(record.counts.changed, 1);
        assert_eq!(record.counts.queued, 0);
        assert_eq!(record.counts.failed, 0);
        assert_eq!(
            record.rows[0].result,
            ChangeRowResult::Done(ChangeRowOutcome::Changed)
        );
        assert_eq!(record.rows[0].before, "#old");
        assert_eq!(record.rows[0].after, "#new");
        assert_eq!(record.summary, "タグを変更 (1 件)");
        assert_eq!(records.entries()[0].counts.queued, 1);
    }

    #[test]
    fn agent_summary_keeps_counts_and_actual_values_through_partial_and_failed_completion() {
        use crate::agent_ipc::changes::{
            ChangeController, ChangeCounts, ChangeRecord, ChangeRow, ChangeRowOutcome,
            ChangeRowResult,
        };
        for tool in ["add_tags", "remove_tags"] {
            let controller = ChangeController::new();
            let record_id = controller.publish(ChangeRecord {
                id: Default::default(),
                at: std::time::SystemTime::UNIX_EPOCH,
                client_name: "fixture".into(),
                tool: tool.into(),
                collection: None,
                counts: ChangeCounts {
                    queued: 3,
                    skipped: 1,
                    ..Default::default()
                },
                summary: "タグの変更を受け付けました (3 件)".into(),
                rows: vec![
                    ChangeRow::default(),
                    ChangeRow::default(),
                    ChangeRow::default(),
                    ChangeRow {
                        result: ChangeRowResult::Done(ChangeRowOutcome::Text("対象外".into())),
                        ..Default::default()
                    },
                ],
                notice: String::new(),
            });
            let changed_action = if tool == "add_tags" {
                TagAction::Added
            } else {
                TagAction::Removed
            };
            for (index, action) in [
                Ok(changed_action),
                Ok(TagAction::NoOp),
                Err("write failed".to_owned()),
            ]
            .into_iter()
            .enumerate()
            {
                let owner = AgentTagChange {
                    controller: controller.clone(),
                    record_id,
                    row_index: index,
                };
                owner.complete(&TagWriteResult {
                    agent: Some(owner.clone()),
                    path: "fixture.jpg".into(),
                    tag_sidecar: None,
                    result: action,
                    tags_before: vec!["#before".into()],
                    tags_after: if index == 1 {
                        vec!["#before".into()]
                    } else {
                        vec!["#after".into()]
                    },
                    tx_id: 1,
                });
                let records = controller.records();
                let records = records.lock().unwrap();
                let record = &records.entries()[0];
                assert_eq!(record.summary, "タグを変更 (1 件)");
                assert_eq!(record.counts.queued, 2 - index);
                assert_eq!(record.counts.skipped, 1);
                assert_eq!(record.counts.total(), 4);
                assert_eq!(record.rows[index].before, "#before");
                assert_eq!(
                    record.rows[index].after,
                    if index == 0 { "#after" } else { "#before" }
                );
            }
            let records = controller.records();
            let records = records.lock().unwrap();
            let record = &records.entries()[0];
            assert_eq!(record.counts.changed, 1);
            assert_eq!(record.counts.unchanged, 1);
            assert_eq!(record.counts.failed, 1);
            assert_eq!(
                record.rows[2].result,
                ChangeRowResult::Failed("write failed".into())
            );
        }
    }

    #[test]
    fn job_kinds_clone() {
        let j1 = TagJobKind::Toggle("tag".into());
        let j2 = TagJobKind::ClearMiv;
        let j3 = TagJobKind::SetTags(vec!["#a".into(), "#b".into()]);
        assert!(matches!(j1.clone(), TagJobKind::Toggle(_)));
        assert!(matches!(j2.clone(), TagJobKind::ClearMiv));
        assert!(matches!(j3.clone(), TagJobKind::SetTags(_)));
    }

    #[test]
    fn published_results_prevent_counter_reset_until_consumed() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let handle = TagWriteHandle::spawn();
        handle.submit(TagWriteJob {
            path: crate::data_dir::get().join("delta.jpg"),
            kind: TagJobKind::Add("tag".into()),
            tag_sidecar: None,
            tx_id: 1,
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while handle.is_busy() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!handle.is_complete_and_drained());
        handle.reset_counters_if_idle();
        assert!(handle.has_unconsumed_batch());
        assert_eq!(handle.total.load(Ordering::Relaxed), 1);
        assert!(handle.try_recv_result().unwrap().result.is_ok());
        assert!(handle.is_complete_and_drained());
        handle.reset_counters_if_idle();
        assert!(!handle.has_unconsumed_batch());
    }

    /// `is_busy()` は互換フィールド `pending_in_writer > 0` も busy 扱いにする。
    #[test]
    fn is_busy_reflects_pending_in_writer() {
        let total = Arc::new(AtomicUsize::new(1));
        let done = Arc::new(AtomicUsize::new(1));
        let failures = Arc::new(AtomicUsize::new(0));
        let pending_in_writer = Arc::new(AtomicUsize::new(1));
        let (_job_tx, _job_rx) = unbounded::<TagWriteJob>();
        let (_result_tx, result_rx) = unbounded::<TagWriteResult>();
        let (_auto_result_tx, auto_result_rx) = unbounded::<AutoTagWriteResult>();
        let shutdown = Arc::new(AtomicBool::new(false));

        // 実スレッドを使わずに、handle だけ組み立てて is_busy の論理を検証する。
        // (Arc を流用、worker スレッド無しなので _thread は None)
        let handle = TagWriteHandle {
            job_tx: _job_tx,
            result_rx,
            auto_result_rx,
            total,
            user_total: AtomicUsize::new(1),
            done,
            failures,
            pending_in_writer: pending_in_writer.clone(),
            _thread: None,
            shutdown,
            release_db_requested: Arc::new(AtomicBool::new(false)),
            db_released: Arc::new(AtomicBool::new(false)),
        };

        // total == done でも、pending_in_writer > 0 なら busy。
        assert!(handle.is_busy(), "pending が残る間は busy を維持する");

        // pending クリア後に busy が下がる。
        pending_in_writer.store(0, Ordering::Relaxed);
        assert!(!handle.is_busy(), "pending クリア後は busy=false");
    }

    #[test]
    fn db_release_pauses_queue_and_resume_reopens_without_losing_jobs() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let path = crate::data_dir::get().join("release-handshake.jpg");
        let handle = TagWriteHandle::spawn();

        handle.submit(TagWriteJob {
            path: path.clone(),
            kind: TagJobKind::Add("before-release".to_string()),
            tag_sidecar: None,
            tx_id: 1,
        });
        let first = wait_for_result(&handle, Duration::from_secs(5));
        assert!(first.result.is_ok(), "release前のjobが成功する");

        handle.request_db_release();
        let done_before_pause = handle.done.load(Ordering::Relaxed);
        handle.submit(TagWriteJob {
            path: path.clone(),
            kind: TagJobKind::Add("during-release".to_string()),
            tag_sidecar: None,
            tx_id: 2,
        });
        let release_deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !handle.db_released() {
            assert!(
                std::time::Instant::now() < release_deadline,
                "workerが上限内にtags.dbを解放する"
            );
            std::thread::sleep(Duration::from_millis(10));
        }

        std::thread::sleep(Duration::from_millis(350));
        assert_eq!(
            handle.done.load(Ordering::Relaxed),
            done_before_pause,
            "解放要求中のjobを処理しない"
        );
        assert!(
            handle.try_recv_result().is_none(),
            "解放要求中のjobを失敗結果へ変換しない"
        );

        handle.resume_db();
        let second = wait_for_result(&handle, Duration::from_secs(5));
        assert!(second.result.is_ok(), "再開後の保留jobが成功する");

        let db = crate::tags_db::TagsDb::open_at(&crate::data_dir::get().join("tags.db")).unwrap();
        let tags = db.display_tags_for_item(&crate::tags_db::item_key_for_path(&path));
        assert!(tags.contains(&"#before-release".to_string()));
        assert!(
            tags.contains(&"#during-release".to_string()),
            "遅延再open後も解放中に投入したjobを失わない"
        );
    }

    fn wait_for_result(handle: &TagWriteHandle, timeout: Duration) -> TagWriteResult {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if let Some(result) = handle.try_recv_result() {
                return result;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "tag write result must arrive before timeout"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
