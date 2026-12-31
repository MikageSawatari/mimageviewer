//! Tantivy IndexWriter の優先度付きディスパッチャー (CLAUDE.md 並行処理ガイダンス準拠)。
//!
//! ## 背景
//!
//! Tantivy は 1 Index につき IndexWriter を 1 本しか許さない。
//! 旧設計は `Arc<Mutex<IndexWriter>>` を全 supervisor と interactive job で共有し、
//! 各自 `lock()` していたが、indexer supervisor が 1 回 lock を握ったまま
//! `session.apply` で 67 秒間ハードに使い続けるため、ユーザー操作起点の
//! interactive job が分単位で starve するバグが発生した
//! ([panic.log] 2026-04-22 ユーザー再現 + commit 14037af 参照)。
//!
//! ## 採用パターン
//!
//! `src/pdf_loader.rs::PdfWorkerPool` と同じ「Mutex + Condvar で保護した優先度キュー +
//! 専用ディスパッチャースレッド」構造。リソース利用者は Job を enqueue して
//! `mpsc::Receiver` で応答待ち、ディスパッチャーが `Condvar::wait` で起床して
//! `Interactive` を先に、無ければ `Background` を pop して 1 件処理する。
//!
//! - **`Interactive`** = ユーザー操作起点の小ジョブ。
//! - **`Background`** = indexer supervisor の batch ingest など、長時間ジョブの構成要素。
//!
//! 大規模 batch も「sub-batch (= 100 件 upsert + 1 commit) を `Background` で 1 ジョブずつ
//! submit する」設計にすることで、各 sub-batch の境界で dispatcher が Interactive キューを
//! check できる。interactive job の worst-case 待ち時間 = 1 sub-batch 処理時間 (= 1〜2 秒程度)。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use tantivy::IndexWriter;

use crate::fts_index::{self, FtsIndex, IndexDoc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriterPriority {
    /// インタラクティブ操作 (タグ書き込み等)。Background より常に先に処理される。
    Interactive,
    /// バックグラウンド処理 (indexer の batch ingest)。
    Background,
}

/// dispatcher が処理する 1 ジョブ。完了通知は `reply` 経由で同期的に返す。
///
/// `Batch` で複数操作を 1 ジョブにまとめると dispatcher 内で連続実行される (中断されない)。
/// 大規模 ingest は `Batch` を sub-batch サイズ (~100 件) で submit すること — そうすれば
/// 各 sub-batch の境界で Interactive ジョブが割り込める。
enum WriterJob {
    Upsert {
        doc: IndexDoc,
        reply: mpsc::Sender<tantivy::Result<()>>,
    },
    Delete {
        path: String,
        reply: mpsc::Sender<()>,
    },
    Commit {
        reload: bool,
        reply: mpsc::Sender<tantivy::Result<()>>,
    },
    Batch {
        upserts: Vec<IndexDoc>,
        deletes: Vec<String>,
        commit_after: bool,
        reload_after_commit: bool,
        reply: mpsc::Sender<tantivy::Result<()>>,
    },
    #[cfg(test)]
    TestBlock {
        started: mpsc::Sender<()>,
        release: mpsc::Receiver<()>,
        reply: mpsc::Sender<()>,
    },
    PurgeFavorite {
        favorite_id: uuid::Uuid,
        reply: mpsc::Sender<tantivy::Result<()>>,
    },
    PurgePathRanges {
        ranges: Vec<crate::metadata_ownership::PathRange>,
        reply: mpsc::Sender<tantivy::Result<()>>,
    },
    #[cfg(test)]
    TestMark {
        label: &'static str,
        completed: mpsc::Sender<&'static str>,
    },
    #[cfg(test)]
    TestSetReloadFailure { fail: bool, reply: mpsc::Sender<()> },
}

#[derive(Default)]
struct Queue {
    interactive: VecDeque<WriterJob>,
    background: VecDeque<WriterJob>,
    /// Drop が立てる停止要求。**キューと同じ Mutex の内側に置く。**
    ///
    /// 以前は `Arc<AtomicBool>` を Mutex の外で立てていたため、dispatcher が
    /// 「述語を確認したが、まだ `wait` に入っていない」瞬間に Drop が `notify_all`
    /// すると起床通知が誰にも届かず、dispatcher は永久に眠り、Drop の `join` も
    /// 返らなかった (2026-09-01、リリースの test gate が
    /// `ingest_worker::tests::cancel_mid_ingest_flushes_partial_and_returns_cancelled`
    /// でハング。cdb で両スレッドのスタックを採取して確定)。
    ///
    /// 述語を守っている Mutex の内側へ置けば、この窓は構造的に消える。job の投入
    /// (`submit`) が最初からこの形だったのと同じ規則になる。
    stop_requested: bool,
}

/// ログ prefix (検索しやすさのため固定文字列を一箇所に)。
const LOG_PREFIX: &str = "[fts-dispatcher]";

/// 単一ディスパッチャースレッド + 優先度キュー構造。`start` で起動し、Drop で停止する。
/// 利用者は `upsert` / `delete` / `commit` / `batch` ヘルパ経由で同期的に処理を依頼する。
pub struct FtsWriterDispatcher {
    queue: Arc<(Mutex<Queue>, Condvar)>,
    thread: Mutex<Option<JoinHandle<()>>>,
    reporter: Option<Arc<crate::fts_integrity::FailureReporter>>,
    #[cfg(test)]
    batch_gate: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
}

impl FtsWriterDispatcher {
    /// dispatcher を起動する。`writer` の所有権を dispatcher スレッドに渡す。
    /// `fts` は commit 後の reader reload で使う (dispatcher スレッド内に move される)。
    pub fn start(writer: IndexWriter, fts: Arc<FtsIndex>) -> Arc<Self> {
        Self::start_inner(writer, fts, None)
    }

    /// Manager-owned production entry: report jobs before replying and asynchronous merges
    /// regardless of whether any consumer survives. The callback holds no Index/writer handles.
    pub fn start_with_reporter(
        writer: IndexWriter,
        fts: Arc<FtsIndex>,
        reporter: Arc<crate::fts_integrity::FailureReporter>,
    ) -> Arc<Self> {
        let merge_reporter = Arc::clone(&reporter);
        writer.set_merge_failure_handler(move |error| {
            merge_reporter.report("tantivy automatic merge/publication", error);
        });
        Self::start_inner(writer, fts, Some(reporter))
    }

    fn start_inner(
        writer: IndexWriter,
        fts: Arc<FtsIndex>,
        reporter: Option<Arc<crate::fts_integrity::FailureReporter>>,
    ) -> Arc<Self> {
        let queue = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let q_clone = Arc::clone(&queue);
        let worker_reporter = reporter.clone();
        let thread = std::thread::Builder::new()
            .name("fts-writer-dispatcher".into())
            .spawn(move || run_dispatcher(q_clone, writer, fts, worker_reporter))
            .expect("fts-writer-dispatcher spawn");
        Arc::new(Self {
            queue,
            thread: Mutex::new(Some(thread)),
            reporter,
            #[cfg(test)]
            batch_gate: Mutex::new(None),
        })
    }

    /// SQLite failures are reported at their origin; propagated Tantivy errors already were.
    pub(crate) fn report_failure<E: std::fmt::Display + std::fmt::Debug + ?Sized>(
        &self,
        origin: &str,
        error: &E,
    ) {
        if let Some(reporter) = &self.reporter {
            reporter.report(origin, error);
        } else {
            crate::logger::log(format!(
                "{LOG_PREFIX} {origin} failed: {error}; detail={error:?}"
            ));
        }
    }

    pub(crate) fn report_file_list_failure(&self) {
        if let Some(reporter) = &self.reporter {
            reporter.report_file_list_failure();
        }
    }

    /// 1 件 upsert を依頼して完了を待つ。
    pub fn upsert(&self, doc: IndexDoc, priority: WriterPriority) -> tantivy::Result<()> {
        self.submit_with_reply(priority, |reply| WriterJob::Upsert { doc, reply })
    }

    /// 1 件 delete を依頼して完了を待つ (delete は失敗しないので Result 不要)。
    pub fn delete(&self, path: String, priority: WriterPriority) {
        let (tx, rx) = mpsc::channel();
        self.submit(WriterJob::Delete { path, reply: tx }, priority);
        let _ = rx.recv();
    }

    /// commit を依頼して完了を待つ。`reload=true` なら成功時に reader reload も行う。
    pub fn commit(&self, reload: bool, priority: WriterPriority) -> tantivy::Result<()> {
        self.submit_with_reply(priority, |reply| WriterJob::Commit { reload, reply })
    }

    /// upsert / delete を一括で送る (sub-batch)。`commit_after=true` で末尾 commit。
    /// 1 ジョブ = 1 sub-batch なので、これを 100 件ずつ submit するのが背景 ingest の標準形。
    pub fn batch(
        &self,
        upserts: Vec<IndexDoc>,
        deletes: Vec<String>,
        commit_after: bool,
        reload_after_commit: bool,
        priority: WriterPriority,
    ) -> tantivy::Result<()> {
        self.submit_with_reply(priority, |reply| WriterJob::Batch {
            upserts,
            deletes,
            commit_after,
            reload_after_commit,
            reply,
        })
    }

    /// Submit a batch, but stop waiting when the owning worker is cancelled.
    /// A submitted job may still complete. Errors are reported by the owner even after
    /// cancellation abandons the reply; FS/SQLite scans do not prove Tantivy integrity.
    pub fn batch_cancellable(
        &self,
        upserts: Vec<IndexDoc>,
        deletes: Vec<String>,
        commit_after: bool,
        reload_after_commit: bool,
        priority: WriterPriority,
        cancel: &AtomicBool,
    ) -> tantivy::Result<bool> {
        const CANCEL_POLL: std::time::Duration = std::time::Duration::from_millis(50);
        if cancel.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let (tx, rx) = mpsc::channel();
        self.submit(
            WriterJob::Batch {
                upserts,
                deletes,
                commit_after,
                reload_after_commit,
                reply: tx,
            },
            priority,
        );
        #[cfg(test)]
        if let Some((started, release)) = self.batch_gate.lock().unwrap().take() {
            let _ = started.send(());
            let _ = release.recv();
        }
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Ok(false);
            }
            match rx.recv_timeout(CANCEL_POLL) {
                Ok(result) => return result.map(|()| true),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(tantivy::TantivyError::SystemError(LOG_PREFIX.to_owned()));
                }
            }
        }
    }

    /// Remove the current ID's terms, commit and reload before the caller touches SQLite.
    /// Reconfiguration uses Background FIFO so cancelled, already queued batches finish first.
    pub fn purge_favorite(
        &self,
        favorite_id: uuid::Uuid,
        priority: WriterPriority,
    ) -> tantivy::Result<()> {
        self.submit_with_reply(priority, |reply| WriterJob::PurgeFavorite {
            favorite_id,
            reply,
        })
    }

    /// SQLite に未反映の文書も raw path の範囲で消す。再構成では Background FIFO を使う。
    /// commit / reload の成功後に、呼び出し側が同じ範囲の SQLite 行を消す。
    pub fn purge_path_ranges(
        &self,
        ranges: Vec<crate::metadata_ownership::PathRange>,
        priority: WriterPriority,
    ) -> tantivy::Result<()> {
        self.submit_with_reply(priority, |reply| WriterJob::PurgePathRanges {
            ranges,
            reply,
        })
    }

    /// Result-returning jobs share reply handling; disconnected workers return SystemError.
    fn submit_with_reply<F>(&self, priority: WriterPriority, build: F) -> tantivy::Result<()>
    where
        F: FnOnce(mpsc::Sender<tantivy::Result<()>>) -> WriterJob,
    {
        let (tx, rx) = mpsc::channel();
        self.submit(build(tx), priority);
        rx.recv().unwrap_or_else(|_| {
            Err(tantivy::TantivyError::SystemError(format!(
                "{LOG_PREFIX} reply channel closed"
            )))
        })
    }

    fn submit(&self, job: WriterJob, priority: WriterPriority) {
        let (mtx, cv) = &*self.queue;
        let mut q = mtx.lock().unwrap();
        match priority {
            WriterPriority::Interactive => q.interactive.push_back(job),
            WriterPriority::Background => q.background.push_back(job),
        }
        // notify_one で十分 (dispatcher は 1 スレッドのみ)
        cv.notify_one();
    }

    /// pending 状況のスナップショット (`(interactive, background)` 件数)。perf/log 用。
    pub fn pending_snapshot(&self) -> (usize, usize) {
        let (mtx, _) = &*self.queue;
        let q = mtx.lock().unwrap();
        (q.interactive.len(), q.background.len())
    }

    #[cfg(test)]
    pub(crate) fn test_take_failure_notifications(&self) -> Vec<&'static str> {
        self.reporter
            .as_ref()
            .map(|reporter| reporter.take_notifications())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn test_gate_next_batch(&self) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        *self.batch_gate.lock().unwrap() = Some((started_tx, release_rx));
        (started_rx, release_tx)
    }

    #[cfg(test)]
    pub(crate) fn test_set_reload_failure(&self, fail: bool) {
        let (tx, rx) = mpsc::channel();
        self.submit(
            WriterJob::TestSetReloadFailure { fail, reply: tx },
            WriterPriority::Interactive,
        );
        rx.recv().unwrap();
    }

    #[cfg(test)]
    pub(crate) fn submit_test_block(
        &self,
        priority: WriterPriority,
    ) -> (mpsc::Receiver<()>, mpsc::Sender<()>, mpsc::Receiver<()>) {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (reply_tx, reply_rx) = mpsc::channel();
        self.submit(
            WriterJob::TestBlock {
                started: started_tx,
                release: release_rx,
                reply: reply_tx,
            },
            priority,
        );
        (started_rx, release_tx, reply_rx)
    }

    #[cfg(test)]
    pub(crate) fn submit_test_mark(
        &self,
        label: &'static str,
        completed: mpsc::Sender<&'static str>,
        priority: WriterPriority,
    ) {
        self.submit(WriterJob::TestMark { label, completed }, priority);
    }
}

impl Drop for FtsWriterDispatcher {
    fn drop(&mut self) {
        let (mtx, cv) = &*self.queue;
        {
            // 停止要求は必ず Mutex の内側で立てる。外で立てると、dispatcher が
            // 述語を見てから `wait` へ入るまでの間に notify が飛び、失われる。
            // poison は無視する (どこかで panic しても停止要求は届かせる)。
            let mut q = mtx.lock().unwrap_or_else(|e| e.into_inner());
            q.stop_requested = true;
        }
        cv.notify_all();
        if let Some(t) = self.thread.lock().ok().and_then(|mut g| g.take()) {
            let _ = t.join();
        }
    }
}

/// dispatcher のメインループ。Interactive を最優先、それも無ければ Background を 1 件処理。
/// 空なら `Condvar::wait` で起床待ち。
fn run_dispatcher(
    queue: Arc<(Mutex<Queue>, Condvar)>,
    mut writer: IndexWriter,
    fts: Arc<FtsIndex>,
    reporter: Option<Arc<crate::fts_integrity::FailureReporter>>,
) {
    crate::logger::log(format!("{LOG_PREFIX} started"));
    loop {
        let job = {
            let (mtx, cv) = &*queue;
            let mut q = mtx.lock().unwrap();
            loop {
                if q.stop_requested && q.interactive.is_empty() && q.background.is_empty() {
                    crate::logger::log(format!("{LOG_PREFIX} shutdown clean"));
                    return;
                }
                if let Some(j) = q.interactive.pop_front() {
                    break j;
                }
                if let Some(j) = q.background.pop_front() {
                    break j;
                }
                q = cv.wait(q).unwrap();
            }
        };
        process_job(&mut writer, &fts, job, reporter.as_deref());
    }
}

fn observe<T>(
    result: tantivy::Result<T>,
    reporter: Option<&crate::fts_integrity::FailureReporter>,
    context: &str,
    phase: &str,
) -> tantivy::Result<T> {
    if let Err(error) = &result {
        let origin = format!("{LOG_PREFIX} {context} phase={phase}");
        if let Some(reporter) = reporter {
            reporter.report(&origin, error);
        } else {
            crate::logger::log(format!("{origin} failed: {error}; detail={error:?}"));
        }
    }
    result
}

fn commit_and_reload(
    writer: &mut IndexWriter,
    fts: &FtsIndex,
    reload: bool,
    reporter: Option<&crate::fts_integrity::FailureReporter>,
    context: &str,
) -> tantivy::Result<()> {
    observe(writer.commit(), reporter, context, "commit")?;
    if reload {
        observe(reload_reader(fts), reporter, context, "reader_reload")?;
    }
    Ok(())
}

fn process_job(
    writer: &mut IndexWriter,
    fts: &FtsIndex,
    job: WriterJob,
    reporter: Option<&crate::fts_integrity::FailureReporter>,
) {
    match job {
        WriterJob::Upsert { doc, reply } => {
            let context = format!("job=upsert favorite={} batch=1", doc.favorite_id);
            let r = observe(
                fts_index::upsert_doc(writer, fts.fields(), &doc),
                reporter,
                &context,
                "upsert",
            );
            let _ = reply.send(r);
        }
        WriterJob::Delete { path, reply } => {
            fts_index::delete_doc(writer, fts.fields(), &path);
            let _ = reply.send(());
        }
        WriterJob::Commit { reload, reply } => {
            let r = commit_and_reload(writer, fts, reload, reporter, "job=commit");
            let _ = reply.send(r);
        }
        WriterJob::PurgeFavorite { favorite_id, reply } => {
            writer.delete_term(tantivy::Term::from_field_text(
                fts.fields().favorite_id,
                &favorite_id.to_string(),
            ));
            let context = format!("job=purge_favorite favorite={favorite_id}");
            let result = commit_and_reload(writer, fts, true, reporter, &context);
            let _ = reply.send(result);
        }
        WriterJob::PurgePathRanges { ranges, reply } => {
            let context = format!("job=purge_path_ranges ranges={}", ranges.len());
            let result = (|| {
                for range in ranges {
                    let query = tantivy::query::RangeQuery::new(
                        std::ops::Bound::Included(tantivy::Term::from_field_text(
                            fts.fields().path,
                            &range.start,
                        )),
                        std::ops::Bound::Excluded(tantivy::Term::from_field_text(
                            fts.fields().path,
                            &range.end,
                        )),
                    );
                    observe(
                        writer.delete_query(Box::new(query)),
                        reporter,
                        &context,
                        "delete_query",
                    )?;
                }
                commit_and_reload(writer, fts, true, reporter, &context)
            })();
            let _ = reply.send(result);
        }
        WriterJob::Batch {
            upserts,
            deletes,
            commit_after,
            reload_after_commit,
            reply,
        } => {
            let r = process_batch(
                writer,
                fts,
                upserts,
                deletes,
                commit_after,
                reload_after_commit,
                reporter,
            );
            let _ = reply.send(r);
        }
        #[cfg(test)]
        WriterJob::TestBlock {
            started,
            release,
            reply,
        } => {
            let _ = started.send(());
            let _ = release.recv();
            let _ = reply.send(());
        }
        #[cfg(test)]
        WriterJob::TestMark { label, completed } => {
            let _ = completed.send(label);
        }
        #[cfg(test)]
        WriterJob::TestSetReloadFailure { fail, reply } => {
            TEST_RELOAD_FAILURE.with(|value| value.set(fail));
            let _ = reply.send(());
        }
    }
}

fn process_batch(
    writer: &mut IndexWriter,
    fts: &FtsIndex,
    upserts: Vec<IndexDoc>,
    deletes: Vec<String>,
    commit_after: bool,
    reload_after_commit: bool,
    reporter: Option<&crate::fts_integrity::FailureReporter>,
) -> tantivy::Result<()> {
    let context = format!(
        "job=batch upserts={} deletes={} favorite={:?}",
        upserts.len(),
        deletes.len(),
        upserts.first().map(|doc| doc.favorite_id)
    );
    for path in &deletes {
        fts_index::delete_doc(writer, fts.fields(), path);
    }
    for doc in &upserts {
        observe(
            fts_index::upsert_doc(writer, fts.fields(), doc),
            reporter,
            &context,
            "upsert",
        )?;
    }
    if commit_after {
        commit_and_reload(writer, fts, reload_after_commit, reporter, &context)?;
    }
    Ok(())
}

#[cfg(test)]
thread_local! { static TEST_RELOAD_FAILURE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

fn reload_reader(fts: &FtsIndex) -> tantivy::Result<()> {
    #[cfg(test)]
    if TEST_RELOAD_FAILURE.with(|value| value.get()) {
        return Err(tantivy::TantivyError::SystemError(
            "injected reader reload failure".into(),
        ));
    }
    fts.reload_reader()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fts_index::{Container, IndexDoc, IndexKind};
    use crate::ingest_text::PerSourceText;
    use crate::search_index_db::normalize_path;
    use std::path::PathBuf;
    use tempfile::TempDir;
    use uuid::Uuid;

    #[test]
    fn every_publication_job_reports_once_even_when_reply_is_abandoned() {
        let tmp = TempDir::new().unwrap();
        let meta =
            Arc::new(crate::fts_meta::FtsMetaDb::open_at(&tmp.path().join("meta.db")).unwrap());
        let reporter = crate::fts_integrity::FailureReporter::new(meta.clone());
        let fts = Arc::new(FtsIndex::open_at(&tmp.path().join("fts")).unwrap());
        let dispatcher =
            FtsWriterDispatcher::start_with_reporter(fts.writer().unwrap(), fts, reporter.clone());
        dispatcher.test_set_reload_failure(true);
        let ranges = crate::metadata_ownership::OwnedRange {
            root: "c:/pictures".into(),
            exclusions: Vec::new(),
        }
        .sql_ranges();
        assert!(
            dispatcher
                .batch(
                    Vec::new(),
                    Vec::new(),
                    true,
                    true,
                    WriterPriority::Background
                )
                .is_err()
        );
        assert_eq!(reporter.take_notifications().len(), 1);
        assert!(
            dispatcher
                .purge_favorite(Uuid::new_v4(), WriterPriority::Background)
                .is_err()
        );
        assert_eq!(reporter.take_notifications().len(), 1);
        assert!(
            dispatcher
                .purge_path_ranges(ranges, WriterPriority::Background)
                .is_err()
        );
        assert_eq!(reporter.take_notifications().len(), 1);
        let (reply, abandoned) = mpsc::channel();
        drop(abandoned);
        dispatcher.submit(
            WriterJob::Commit {
                reload: true,
                reply,
            },
            WriterPriority::Background,
        );
        let (completed, wait) = mpsc::channel();
        dispatcher.submit_test_mark("finished", completed, WriterPriority::Background);
        assert_eq!(
            wait.recv_timeout(std::time::Duration::from_secs(10))
                .unwrap(),
            "finished"
        );
        assert_eq!(reporter.take_notifications().len(), 1);
        assert!(meta.tantivy_rebuild_pending().unwrap());
        dispatcher.test_set_reload_failure(false);
        dispatcher.commit(true, WriterPriority::Background).unwrap();
        assert!(meta.tantivy_rebuild_pending().unwrap());
        assert!(reporter.take_notifications().is_empty());
    }

    fn setup() -> (TempDir, Arc<FtsIndex>, Arc<FtsWriterDispatcher>) {
        let tmp = TempDir::new().unwrap();
        let fts = Arc::new(FtsIndex::open_at(&tmp.path().join("fts_index")).unwrap());
        let writer = fts.writer().unwrap();
        let disp = FtsWriterDispatcher::start(writer, Arc::clone(&fts));
        (tmp, fts, disp)
    }

    /// Drop は「停止要求 → 起床 → join」で必ず戻る。
    ///
    /// 以前は停止要求を Mutex の外で立てていたため、dispatcher が述語を見てから
    /// `wait` へ入るまでの窓で notify が失われ、Drop の join が永久に返らなかった
    /// (2026-09-01、リリースの test gate がハング)。
    ///
    /// その窓を狙って踏む: 1 件処理させ、**完了通知を受け取った直後**に drop する。
    /// その瞬間 dispatcher は返信を送り終えてループ先頭へ戻る途中、つまり
    /// 「lock → 述語確認 → wait」のまさに手前にいる。
    ///
    /// **ハングではなく失敗させる**ため、drop を別スレッドで回して時間で打ち切る。
    /// 打ち切ったスレッドは join しない (ハングしている以上返らない)。
    #[test]
    fn dropping_the_dispatcher_always_returns() {
        const ROUNDS: usize = 300;
        let (done_tx, done_rx) = mpsc::channel::<usize>();
        std::thread::spawn(move || {
            for round in 0..ROUNDS {
                let (_tmp, _fts, disp) = setup();
                let (mark_tx, mark_rx) = mpsc::channel();
                disp.submit_test_mark("warm", mark_tx, WriterPriority::Interactive);
                assert_eq!(mark_rx.recv().unwrap(), "warm");
                drop(disp);
                if done_tx.send(round).is_err() {
                    return;
                }
            }
        });

        for round in 0..ROUNDS {
            match done_rx.recv_timeout(std::time::Duration::from_secs(30)) {
                Ok(seen) => assert_eq!(seen, round),
                Err(_) => panic!("{round} 回目の drop が 30 秒返らなかった"),
            }
        }
    }
    fn sample_doc(path: &str, fav: Uuid, text: &str) -> IndexDoc {
        let key = normalize_path(&PathBuf::from(path));
        IndexDoc {
            display_path: key.clone(),
            path: key,
            container: Container::Fs,
            zip_entry: String::new(),
            favorite_id: fav,
            kind: IndexKind::Image,
            mtime: 0,
            file_size: 0,
            norms: PerSourceText {
                name: crate::search_norm::normalize_for_match(text),
                ..PerSourceText::default()
            },
        }
    }

    #[test]
    fn upsert_then_commit_makes_doc_searchable() {
        let (_tmp, fts, disp) = setup();
        let fav = Uuid::new_v4();
        disp.upsert(
            sample_doc("c:/a.jpg", fav, "夕焼け 海辺"),
            WriterPriority::Background,
        )
        .unwrap();
        disp.commit(true, WriterPriority::Background).unwrap();

        let favs = [fav];
        let q = fts_index::build_bigram_and_query(
            fts.fields(),
            &["夕焼け"],
            &crate::fts_index::QueryFilters {
                favorite_ids: Some(&favs),
                ..Default::default()
            },
        )
        .unwrap();
        let searcher = fts.searcher();
        let hits = fts_index::search_page(&searcher, fts.fields(), &q, 0, 10).unwrap();
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn interactive_preempts_queued_background() {
        // dispatcher を明示イベントで停止し、4 job が同時に queue に入った状態を作る。
        // wall-clock sleep / elapsed 比較を使わず、release 後の完了イベント順を検証する。
        let (_tmp, _fts, disp) = setup();
        let (started, release, blocker_done) = disp.submit_test_block(WriterPriority::Background);
        started
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        let (completed_tx, completed_rx) = mpsc::channel();

        for _ in 0..3 {
            disp.submit_test_mark(
                "background",
                completed_tx.clone(),
                WriterPriority::Background,
            );
        }
        disp.submit_test_mark("interactive", completed_tx, WriterPriority::Interactive);
        assert_eq!(
            disp.pending_snapshot(),
            (1, 3),
            "interactive 1 + background 3 が同時に並ぶ"
        );

        release.send(()).unwrap();
        blocker_done
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        assert_eq!(
            completed_rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap(),
            "interactive"
        );
        for _ in 0..3 {
            assert_eq!(
                completed_rx
                    .recv_timeout(std::time::Duration::from_secs(10))
                    .unwrap(),
                "background"
            );
        }
    }

    #[test]
    fn batch_runs_atomically() {
        let (_tmp, fts, disp) = setup();
        let fav = Uuid::new_v4();
        let docs: Vec<_> = (0..10)
            .map(|i| sample_doc(&format!("c:/{i}.jpg"), fav, "夕焼け"))
            .collect();
        disp.batch(docs, vec![], true, true, WriterPriority::Background)
            .unwrap();

        let favs = [fav];
        let q = fts_index::build_bigram_and_query(
            fts.fields(),
            &["夕焼け"],
            &crate::fts_index::QueryFilters {
                favorite_ids: Some(&favs),
                ..Default::default()
            },
        )
        .unwrap();
        let searcher = fts.searcher();
        let hits = fts_index::search_page(&searcher, fts.fields(), &q, 0, 100).unwrap();
        assert_eq!(hits.len(), 10);
    }

    #[test]
    fn id_term_purge_keeps_reowned_path_and_removes_tantivy_only_documents() {
        let (_tmp, fts, disp) = setup();
        let old = Uuid::new_v4();
        let new = Uuid::new_v4();
        disp.batch(
            vec![
                sample_doc("c:/shared.jpg", old, "夕焼け"),
                sample_doc("c:/orphan.jpg", old, "夕焼け"),
            ],
            vec![],
            true,
            true,
            WriterPriority::Background,
        )
        .unwrap();
        disp.batch(
            vec![sample_doc("c:/shared.jpg", new, "夕焼け")],
            vec![],
            true,
            true,
            WriterPriority::Background,
        )
        .unwrap();
        disp.purge_favorite(old, WriterPriority::Background)
            .unwrap();
        let query =
            fts_index::build_bigram_and_query(fts.fields(), &["夕焼け"], &Default::default())
                .unwrap();
        let hits = fts_index::search_page(&fts.searcher(), fts.fields(), &query, 0, 100).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, "c:/shared.jpg");
    }

    #[test]
    fn commit_and_id_purge_propagate_reload_failure() {
        let (_tmp, _fts, disp) = setup();
        disp.test_set_reload_failure(true);
        assert!(disp.commit(true, WriterPriority::Background).is_err());
        assert!(
            disp.purge_favorite(Uuid::new_v4(), WriterPriority::Background)
                .is_err()
        );
        disp.test_set_reload_failure(false);
        disp.commit(true, WriterPriority::Background).unwrap();
    }

    #[test]
    fn cancellable_batch_stops_waiting_behind_a_blocked_dispatcher() {
        let (_tmp, _fts, disp) = setup();
        let (started, release, blocker_done) = disp.submit_test_block(WriterPriority::Background);
        started
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        let (submitted, release_submitter) = disp.test_gate_next_batch();

        let cancel = Arc::new(AtomicBool::new(false));
        let (done_tx, done_rx) = mpsc::channel();
        let disp_worker = Arc::clone(&disp);
        let cancel_worker = Arc::clone(&cancel);
        let worker = std::thread::spawn(move || {
            let completed = disp_worker
                .batch_cancellable(
                    vec![],
                    vec![],
                    true,
                    false,
                    WriterPriority::Background,
                    &cancel_worker,
                )
                .unwrap();
            done_tx.send(completed).unwrap();
        });

        submitted
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        cancel.store(true, Ordering::Relaxed);
        release_submitter.send(()).unwrap();
        assert!(
            !done_rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap()
        );

        release.send(()).unwrap();
        blocker_done
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn cancelled_background_batch_finishes_before_background_id_cleanup() {
        let (_tmp, fts, disp) = setup();
        let id = Uuid::new_v4();
        let (started, release_dispatcher, blocker_done) =
            disp.submit_test_block(WriterPriority::Background);
        started
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        let (submitted, release_submitter) = disp.test_gate_next_batch();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let worker_disp = disp.clone();
        let worker = std::thread::spawn(move || {
            worker_disp
                .batch_cancellable(
                    vec![sample_doc("c:/cancelled.jpg", id, "夕焼け")],
                    vec![],
                    true,
                    true,
                    WriterPriority::Background,
                    &worker_cancel,
                )
                .unwrap()
        });
        submitted
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        cancel.store(true, Ordering::SeqCst);
        release_submitter.send(()).unwrap();
        assert!(!worker.join().unwrap());
        let (purge_tx, purge_rx) = mpsc::channel();
        disp.submit(
            WriterJob::PurgeFavorite {
                favorite_id: id,
                reply: purge_tx,
            },
            WriterPriority::Background,
        );
        assert_eq!(disp.pending_snapshot(), (0, 2));
        release_dispatcher.send(()).unwrap();
        blocker_done
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        purge_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert!(
            fts_index::find_doc_by_path(&fts.searcher(), fts.fields(), "c:/cancelled.jpg")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn path_range_purge_follows_cancelled_batch_and_removes_tantivy_only_documents() {
        let (tmp, fts, disp) = setup();
        let meta = crate::fts_meta::FtsMetaDb::open_at(&tmp.path().join("meta.db")).unwrap();
        let id = Uuid::new_v4();
        let root = "c:/a/books";
        let orphan = "c:/a/books/orphan.jpg";
        let neighbor = "c:/a/bookshelf/keep.jpg";
        let known = "c:/a/books/known.jpg";
        meta.upsert_meta_ok(
            known,
            id,
            std::path::Path::new("c:/a"),
            IndexKind::Image,
            1,
            1,
        )
        .unwrap();
        let (started, release_dispatcher, blocker_done) =
            disp.submit_test_block(WriterPriority::Background);
        started
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        let (submitted, release_submitter) = disp.test_gate_next_batch();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let worker_disp = disp.clone();
        let worker = std::thread::spawn(move || {
            worker_disp
                .batch_cancellable(
                    vec![
                        sample_doc(root, id, "sunset"),
                        sample_doc(orphan, id, "sunset"),
                        sample_doc(known, id, "sunset"),
                        sample_doc(neighbor, id, "sunset"),
                    ],
                    vec![],
                    true,
                    true,
                    WriterPriority::Background,
                    &worker_cancel,
                )
                .unwrap()
        });
        submitted
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        cancel.store(true, Ordering::SeqCst);
        release_submitter.send(()).unwrap();
        assert!(!worker.join().unwrap());
        assert!(
            meta.get(orphan).unwrap().is_none(),
            "cancelled batch has no SQLite row"
        );

        let ranges = crate::metadata_ownership::OwnedRange {
            root: root.into(),
            exclusions: Vec::new(),
        }
        .sql_ranges();
        let (purge_tx, purge_rx) = mpsc::channel();
        disp.submit(
            WriterJob::PurgePathRanges {
                ranges: ranges.clone(),
                reply: purge_tx,
            },
            WriterPriority::Background,
        );
        assert_eq!(disp.pending_snapshot(), (0, 2));
        assert!(
            meta.get(known).unwrap().is_some(),
            "SQLite is retained before the writer reply"
        );
        release_dispatcher.send(()).unwrap();
        blocker_done
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        purge_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert_eq!(meta.delete_path_ranges(&ranges).unwrap(), 1);
        for path in [root, orphan, known] {
            assert!(
                fts_index::find_doc_by_path(&fts.searcher(), fts.fields(), path)
                    .unwrap()
                    .is_none(),
                "{path}"
            );
        }
        assert!(
            fts_index::find_doc_by_path(&fts.searcher(), fts.fields(), neighbor)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn path_range_purge_propagates_reload_failure() {
        let (_tmp, _fts, disp) = setup();
        let ranges = crate::metadata_ownership::OwnedRange {
            root: "c:/a/books".into(),
            exclusions: Vec::new(),
        }
        .sql_ranges();
        disp.test_set_reload_failure(true);
        assert!(
            disp.purge_path_ranges(ranges, WriterPriority::Background)
                .is_err()
        );
        disp.test_set_reload_failure(false);
    }
}
