//! ファイルシステム監視 + debounce (docs/archive/search-metadata/search-expansion-design.md §7.1〜7.3)。
//!
//! お気に入りルートを再帰的に watch し、create/modify/remove/rename イベントを
//! 500ms デバウンスして「変更された path 集合」を Diff Applier に送る。
//!
//! ## プラットフォーム
//!
//! Windows: `ReadDirectoryChangesW` (notify-rs が内部で使用)。
//! ネットワーク共有 (SMB, NAS) では通知が届かないこともある。場所の worker は
//! OS 監視の終了を明示の確認・設定変更時だけ見直し、定期走査は追加しない。
//!
//! ## デザイン
//!
//! - `FsWatcher` 構造体が notify::Watcher を保持、crossbeam-channel でイベント受信
//! - 独立スレッドでイベントを集約・デバウンスし、`DebouncedChange` を送信
//! - 500ms ウィンドウ内の同一 path イベントはまとめる
//! - 下流の Diff Applier は `DebouncedChange` を受け取って fts_meta.db と照合
//!
//! ## キャンセル / 停止
//!
//! `FsWatcher` を drop すると notify::Watcher も drop され、内部スレッドも終了する
//! (`notify_stop: AtomicBool` で明示停止)。
//! Windows の OS 監視終了は watch_lost で別に問い合わせ、debounce の終了とは区別する。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use uuid::Uuid;

/// debounce 後に確定した変更イベント。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DebouncedChange {
    pub added_or_renamed: bool,
    pub favorite_id: Uuid,
    pub path: PathBuf,
    pub kind: ChangeKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChangeKind {
    /// 作成 or 変更 (どちらかは mtime/size 比較で後段が判定)
    Upsert,
    /// 削除 or rename 元
    Remove,
}

/// debounce ウィンドウ (§7.2 "デバウンス必須 (notify::event::Event が短時間に数百件")。
const DEBOUNCE_MS: u64 = 500;
/// バッファオーバーフロー時のフル再スキャン通知用。典型は notify-rs が `Any` kind で来る。
pub const OVERFLOW_MARKER_PATH: &str = "<overflow>";

#[cfg(windows)]
struct WatchCompletion {
    events: Mutex<std::sync::mpsc::Receiver<notify::windows::MetaEvent>>,
    completed: AtomicBool,
}
#[cfg(windows)]
impl WatchCompletion {
    fn lost(&self) -> bool {
        for event in self.events.lock().unwrap().try_iter() {
            if event == notify::windows::MetaEvent::SingleWatchComplete {
                self.completed.store(true, Ordering::SeqCst);
            }
        }
        self.completed.load(Ordering::SeqCst)
    }
}
#[cfg(all(test, windows))]
fn watch_completions() -> &'static Mutex<HashMap<String, std::sync::Weak<WatchCompletion>>> {
    static COMPLETIONS: std::sync::OnceLock<
        Mutex<HashMap<String, std::sync::Weak<WatchCompletion>>>,
    > = std::sync::OnceLock::new();
    COMPLETIONS.get_or_init(Default::default)
}
/// Observe completion from the actual watch without extending its lifetime or
/// consuming the notification away from the place worker.
#[cfg(all(test, windows))]
pub(crate) fn watch_lost_for_test(root: &Path) -> bool {
    let completion = watch_completions()
        .lock()
        .unwrap()
        .get(&crate::path_key::normalize_keep_drive(root))
        .and_then(std::sync::Weak::upgrade);
    completion.is_some_and(|completion| completion.lost())
}

/// 1 お気に入り分の watcher。複数お気に入りを同時 watch するなら複数 `FsWatcher` を持つ。
/// `RecursiveMode::Recursive` なのでサブディレクトリも自動的に監視対象に入る。
pub struct FsWatcher {
    favorite_id: Uuid,
    _watcher: RecommendedWatcher, // drop で監視停止
    stop_flag: Arc<AtomicBool>,
    thread_handle: Option<std::thread::JoinHandle<()>>,
    #[cfg(windows)]
    completion: Arc<WatchCompletion>,
}

impl FsWatcher {
    /// `root` を watch してデバウンス済み変更を `out_tx` に送る。
    ///
    /// `favorite_id` は下流の Diff Applier が「どのお気に入りスコープの変更か」を
    /// 判別するためにイベントに載せる。
    pub fn start(
        favorite_id: Uuid,
        root: &Path,
        out_tx: Sender<DebouncedChange>,
    ) -> notify::Result<Self> {
        let (raw_tx, raw_rx) = crossbeam_channel::unbounded::<notify::Result<Event>>();

        // notify-rs イベントハンドラ: crossbeam-channel に転送するだけ
        let event_handler = move |res: notify::Result<Event>| {
            let _ = raw_tx.send(res);
        };
        #[cfg(windows)]
        let (meta_tx, meta_rx) = std::sync::mpsc::channel();
        #[cfg(windows)]
        let mut watcher = notify::windows::ReadDirectoryChangesWatcher::create(
            Arc::new(Mutex::new(event_handler)),
            meta_tx,
        )?;
        #[cfg(not(windows))]
        let mut watcher = notify::recommended_watcher(event_handler)?;
        watcher.watch(root, RecursiveMode::Recursive)?;

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_flag_cl = Arc::clone(&stop_flag);

        let handle = std::thread::Builder::new()
            .name(format!("fs-watcher-{}", favorite_id.as_simple()))
            .spawn(move || debounce_loop(favorite_id, raw_rx, out_tx, stop_flag_cl))
            .map_err(|e| notify::Error::generic(&format!("spawn debounce thread: {e}")))?;

        #[cfg(windows)]
        let completion = Arc::new(WatchCompletion {
            events: Mutex::new(meta_rx),
            completed: AtomicBool::new(false),
        });
        #[cfg(all(test, windows))]
        watch_completions().lock().unwrap().insert(
            crate::path_key::normalize_keep_drive(root),
            Arc::downgrade(&completion),
        );
        Ok(Self {
            favorite_id,
            _watcher: watcher,
            stop_flag,
            thread_handle: Some(handle),
            #[cfg(windows)]
            completion,
        })
    }

    pub fn favorite_id(&self) -> Uuid {
        self.favorite_id
    }

    /// The debounce worker is the last in-process link from notify to both metadata and similar
    /// consumers. A terminal worker means the recursive watch can no longer be treated as ready.
    pub fn is_stopped(&self) -> bool {
        self.thread_handle
            .as_ref()
            .is_some_and(std::thread::JoinHandle::is_finished)
    }

    /// Whether notify reported that this single OS watch has ended. This does
    /// not change the debounce worker's lifetime or start any recovery.
    pub fn watch_lost(&self) -> bool {
        #[cfg(windows)]
        {
            self.completion.lost()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
}

impl Drop for FsWatcher {
    fn drop(&mut self) {
        // 停止シグナル: debounce_loop が次の recv_timeout (最長 DEBOUNCE_MS/2 = 250ms) で
        // stop_flag をチェックし、break して終了する。
        // 実装は通常の join で、タイムアウト付き join はしていない (Codex 6 回目指摘 #7):
        //   - 通常ケース: debounce_loop が 250ms 以内に stop_flag を見て終わる → 即 join
        //   - notify 側の Sender が drop される経路: raw_rx が Disconnected → break
        // 多数 favorite を UI スレッドから一斉 drop すると ~250ms × N の累積になる可能性あり。
        // App 統合時は Supervisor drop を UI スレッド外 (別スレッド) に寄せる方針で設計すること。
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(h) = self.thread_handle.take() {
            let _ = h.join();
        }
        // _watcher は self が drop されたときに自動で drop される (DropGuard 同様)
    }
}

/// notify イベントを集約 → 500ms debounce → 確定した変更を送出する。
fn debounce_loop(
    favorite_id: Uuid,
    raw_rx: Receiver<notify::Result<Event>>,
    out_tx: Sender<DebouncedChange>,
    stop_flag: Arc<AtomicBool>,
) {
    // 同一 path の最新イベントだけを覚える (map で上書きしていく)
    let pending: Mutex<HashMap<PathBuf, PendingEntry>> = Mutex::new(HashMap::new());

    loop {
        if stop_flag.load(Ordering::SeqCst) {
            break;
        }
        // 直近で受信できるイベントがあれば貪欲に取り込む
        // タイムアウトで flush の機会を作る
        match raw_rx.recv_timeout(Duration::from_millis(DEBOUNCE_MS / 2)) {
            Ok(Ok(event)) => {
                let mut guard = pending.lock().unwrap();
                absorb_event(&event, &mut guard);
            }
            Ok(Err(e)) => {
                // notify 内部エラー (バッファオーバーフロー等)。
                // 上位レイヤーでは overflow として全再走査をトリガすべき。
                let _ = out_tx.send(DebouncedChange {
                    added_or_renamed: false,
                    favorite_id,
                    path: PathBuf::from(OVERFLOW_MARKER_PATH),
                    kind: ChangeKind::Upsert,
                });
                crate::logger::log(format!("fs-watcher[{favorite_id}]: notify error: {e}"));
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                // flush チェック
            }
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }

        // flush: 最後のイベントから DEBOUNCE_MS 以上経過した entry を送出
        let now = Instant::now();
        let mut to_emit = Vec::new();
        {
            let mut guard = pending.lock().unwrap();
            guard.retain(|path, entry| {
                if now.saturating_duration_since(entry.last_seen).as_millis() as u64 >= DEBOUNCE_MS
                {
                    to_emit.push((path.clone(), entry.kind, entry.added_or_renamed));
                    false
                } else {
                    true
                }
            });
        }
        for (path, kind, added_or_renamed) in to_emit {
            let _ = out_tx.send(DebouncedChange {
                added_or_renamed,
                favorite_id,
                path,
                kind,
            });
        }
    }

    // 終了時に pending に残っているものを全部吐き出す
    let residuals: Vec<_> = {
        let mut guard = pending.lock().unwrap();
        guard
            .drain()
            .map(|(p, e)| (p, e.kind, e.added_or_renamed))
            .collect()
    };
    for (path, kind, added_or_renamed) in residuals {
        let _ = out_tx.send(DebouncedChange {
            added_or_renamed,
            favorite_id,
            path,
            kind,
        });
    }
}

struct PendingEntry {
    added_or_renamed: bool,
    kind: ChangeKind,
    last_seen: Instant,
}

/// 1 件の notify::Event を pending map に吸収する。
fn absorb_event(event: &Event, pending: &mut HashMap<PathBuf, PendingEntry>) {
    use notify::event::{ModifyKind, RenameMode};
    if event.need_rescan()
        || event.paths.is_empty()
        || matches!(event.kind, EventKind::Any | EventKind::Other)
    {
        pending.insert(
            PathBuf::from(OVERFLOW_MARKER_PATH),
            PendingEntry {
                added_or_renamed: false,
                kind: ChangeKind::Upsert,
                last_seen: Instant::now(),
            },
        );
        return;
    }
    let kind = match event.kind {
        // **Windows rename の正確な分解** (docs/search-test-plan.md rename バグ):
        // `ReadDirectoryChangesW` は rename を
        //   1. Modify(Name(From)) 旧パス
        //   2. Modify(Name(To))   新パス
        //   3. (or)  Modify(Name(Both)) で両パスを 1 イベントにまとめる場合あり
        // として届ける。旧パスを Upsert で扱うと「存在しないファイル」扱いで
        // silently no-op → 旧パスが fts_meta / Tantivy に残り続けるバグがあった。
        // From は Remove、To / Both は Upsert に割り当てる。
        EventKind::Modify(ModifyKind::Name(RenameMode::From)) => ChangeKind::Remove,
        EventKind::Modify(ModifyKind::Name(RenameMode::To)) => ChangeKind::Upsert,
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => ChangeKind::Upsert,
        // RenameMode::Any / Other はプラットフォーム依存で情報不足。Upsert 扱いにし、
        // supervisor 側のフォールバック (build_candidate_from_path 失敗 → Remove) で
        // 救う (indexer_supervisor.rs の apply_single_change::Upsert 分岐参照)。
        EventKind::Create(_) | EventKind::Modify(_) => ChangeKind::Upsert,
        EventKind::Remove(_) => ChangeKind::Remove,
        EventKind::Access(_) => return, // 読み取りアクセスは無視
        EventKind::Any | EventKind::Other => unreachable!("handled as overflow above"),
    };
    let added_or_renamed = matches!(
        event.kind,
        EventKind::Create(_)
            | EventKind::Modify(ModifyKind::Name(
                RenameMode::To | RenameMode::Both | RenameMode::Any | RenameMode::Other
            ))
    );
    let now = Instant::now();
    for (index, path) in event.paths.iter().enumerate() {
        // rename は (Remove old + Create new) の 2 イベントで届くので、
        // 同じ path に Remove + Upsert が連続したら Upsert 側を優先 (最新状態を反映)。
        let destination = added_or_renamed
            && !(matches!(
                event.kind,
                EventKind::Modify(ModifyKind::Name(RenameMode::Both))
            ) && index == 0);
        let added_or_renamed = destination || pending.get(path).is_some_and(|p| p.added_or_renamed);
        pending.insert(
            path.clone(),
            PendingEntry {
                added_or_renamed,
                kind,
                last_seen: now,
            },
        );
    }
}

// -----------------------------------------------------------------------
// tests
// -----------------------------------------------------------------------
//
// ReadDirectoryChangesW を実際に起動するテストは CI で flakey になりやすいので、
// `absorb_event` など純粋ロジックに限定した単体テストに留める。
// E2E のテストは統合テスト (tests/) 側で env var ガード付きで追加する予定 (v0.8.x)。

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{CreateKind, ModifyKind, RemoveKind};
    #[test]
    fn addition_flag_survives_later_attribute_modification_and_removal() {
        let path = PathBuf::from("c:/photos/dir");
        let mut pending = HashMap::new();
        absorb_event(
            &make_event(EventKind::Create(CreateKind::Folder), vec![path.clone()]),
            &mut pending,
        );
        absorb_event(
            &make_event(EventKind::Modify(ModifyKind::Any), vec![path.clone()]),
            &mut pending,
        );
        absorb_event(
            &make_event(EventKind::Remove(RemoveKind::Folder), vec![path.clone()]),
            &mut pending,
        );
        assert!(pending[&path].added_or_renamed);
        assert_eq!(pending[&path].kind, ChangeKind::Remove);
    }
    #[test]
    fn rename_both_only_marks_the_destination_as_added() {
        let mut pending = HashMap::new();
        let old = PathBuf::from("c:/old");
        let new = PathBuf::from("c:/new");
        absorb_event(
            &make_event(
                EventKind::Modify(ModifyKind::Name(notify::event::RenameMode::Both)),
                vec![old.clone(), new.clone()],
            ),
            &mut pending,
        );
        assert!(!pending[&old].added_or_renamed);
        assert!(pending[&new].added_or_renamed);
    }

    fn make_event(kind: EventKind, paths: Vec<PathBuf>) -> Event {
        Event {
            kind,
            paths,
            attrs: Default::default(),
        }
    }

    #[test]
    fn create_event_upsert() {
        let mut pending = HashMap::new();
        absorb_event(
            &make_event(
                EventKind::Create(CreateKind::File),
                vec![PathBuf::from("C:/a/b.jpg")],
            ),
            &mut pending,
        );
        assert_eq!(pending.len(), 1);
        assert_eq!(
            pending.get(&PathBuf::from("C:/a/b.jpg")).unwrap().kind,
            ChangeKind::Upsert
        );
    }

    #[test]
    fn remove_event_remove() {
        let mut pending = HashMap::new();
        absorb_event(
            &make_event(
                EventKind::Remove(RemoveKind::File),
                vec![PathBuf::from("C:/a/b.jpg")],
            ),
            &mut pending,
        );
        assert_eq!(
            pending.get(&PathBuf::from("C:/a/b.jpg")).unwrap().kind,
            ChangeKind::Remove
        );
    }

    #[test]
    fn modify_after_remove_becomes_upsert() {
        // rename で (Remove + Create) が連続したら最新状態 (Upsert) で上書きされる
        let p = PathBuf::from("C:/a/b.jpg");
        let mut pending = HashMap::new();
        absorb_event(
            &make_event(EventKind::Remove(RemoveKind::File), vec![p.clone()]),
            &mut pending,
        );
        absorb_event(
            &make_event(EventKind::Create(CreateKind::File), vec![p.clone()]),
            &mut pending,
        );
        assert_eq!(pending.get(&p).unwrap().kind, ChangeKind::Upsert);
    }

    #[test]
    fn access_event_ignored() {
        let mut pending = HashMap::new();
        absorb_event(
            &make_event(
                EventKind::Access(notify::event::AccessKind::Read),
                vec![PathBuf::from("C:/a/b.jpg")],
            ),
            &mut pending,
        );
        assert!(pending.is_empty());
    }

    #[test]
    fn multiple_modifies_same_path_collapse() {
        let p = PathBuf::from("C:/a/b.jpg");
        let mut pending = HashMap::new();
        for _ in 0..10 {
            absorb_event(
                &make_event(EventKind::Modify(ModifyKind::Any), vec![p.clone()]),
                &mut pending,
            );
        }
        assert_eq!(pending.len(), 1, "同じ path は 1 エントリに集約");
    }

    #[test]
    fn unknown_or_pathless_events_become_one_overflow_marker() {
        let mut pending = HashMap::new();
        absorb_event(
            &make_event(EventKind::Any, vec![PathBuf::from("C:/ignored")]),
            &mut pending,
        );
        absorb_event(
            &make_event(EventKind::Create(CreateKind::Any), Vec::new()),
            &mut pending,
        );
        assert_eq!(pending.len(), 1);
        assert_eq!(
            pending
                .get(&PathBuf::from(OVERFLOW_MARKER_PATH))
                .expect("unknown watcher state must request repair")
                .kind,
            ChangeKind::Upsert
        );
    }

    #[test]
    fn notify_rescan_flag_becomes_an_overflow_marker() {
        let mut event = make_event(
            EventKind::Modify(ModifyKind::Metadata(notify::event::MetadataKind::Any)),
            vec![PathBuf::from("C:/a/b.jpg")],
        );
        event.attrs.set_flag(notify::event::Flag::Rescan);
        let mut pending = HashMap::new();
        absorb_event(&event, &mut pending);
        assert_eq!(pending.len(), 1);
        assert!(pending.contains_key(&PathBuf::from(OVERFLOW_MARKER_PATH)));
    }

    #[cfg(windows)]
    #[test]
    fn native_root_removal_reports_watch_lost_without_stopping_debounce() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("watched");
        std::fs::create_dir(&root).unwrap();
        let (tx, _rx) = crossbeam_channel::unbounded();
        let watcher = FsWatcher::start(Uuid::new_v4(), &root, tx).unwrap();
        assert!(!watcher.watch_lost());
        assert!(!watcher.is_stopped());
        std::fs::remove_dir(&root).unwrap();
        let deadline = Instant::now() + Duration::from_secs(60);
        while !watch_lost_for_test(&root) {
            assert!(
                Instant::now() < deadline,
                "notify did not complete the removed watch"
            );
            std::thread::yield_now();
        }
        assert!(watcher.watch_lost(), "completion must remain observable");
        assert!(
            !watcher.is_stopped(),
            "OS completion does not stop debounce"
        );
    }

    #[cfg(windows)]
    #[test]
    fn native_file_add_rename_and_remove_do_not_report_watch_lost() {
        fn wait_change(rx: &Receiver<DebouncedChange>, name: &str, kind: ChangeKind) {
            let deadline = Instant::now() + Duration::from_secs(60);
            loop {
                let event = rx
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .expect("ordinary filesystem change was not delivered");
                if event.path.file_name() == Some(std::ffi::OsStr::new(name)) && event.kind == kind
                {
                    return;
                }
            }
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("watched");
        std::fs::create_dir(&root).unwrap();
        let (tx, rx) = crossbeam_channel::unbounded();
        let watcher = FsWatcher::start(Uuid::new_v4(), &root, tx).unwrap();
        let created = root.join("created.jpg");
        let renamed = root.join("renamed.jpg");
        std::fs::write(&created, b"image").unwrap();
        wait_change(&rx, "created.jpg", ChangeKind::Upsert);
        assert!(!watcher.watch_lost());
        std::fs::rename(&created, &renamed).unwrap();
        wait_change(&rx, "renamed.jpg", ChangeKind::Upsert);
        assert!(!watcher.watch_lost());
        std::fs::remove_file(&renamed).unwrap();
        wait_change(&rx, "renamed.jpg", ChangeKind::Remove);
        assert!(!watcher.watch_lost());
        assert!(!watcher.is_stopped());
    }
}
