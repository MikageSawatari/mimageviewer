//! 「お気に入り」ダイアログ (v0.8.0 で旧 `favorites_editor` + `index_manager` を統合)。
//!
//! 1 つのダイアログで:
//! - 表示名 / 並べ替え / 削除
//! - 名前索引 / メタ索引の ON/OFF
//! - 別バージョン索引の ON/OFF
//! - メタ索引の初期スキャン状態 (完了 / スキャン中)
//! - サムネイル一括作成ダイアログの起動
//!
//! を扱う。旧 2 つのダイアログを別にしていた頃は「フラグは A で切り替え、状態は B で
//! 見る」という導線で分かりにくかったため 1 本化した。
//!
//! 索引メンテナンスは変更監視と起動時の確認で自動同期する。
//! 終了中の変更の確認を省く設定でも「今すぐ確認」で全索引へ手動確認を要求できる。

use crate::ui_dialogs::steady_modal;
use std::time::Duration;

use eframe::egui;

use super::favorite_changes::{FavoriteChange, FavoriteChangeRequest};
use crate::app::App;
use crate::cover_auto_crop::CoverAutoCropScope;
use crate::indexer_supervisor::{FullScanOutcome, SupervisorStats};
use crate::settings::FavoriteCoverAutoCropPreference;
use crate::ui_helpers::{format_bytes, format_count};
mod idle_tab;
mod index_tab;
mod list;
mod right;
mod selection;
mod widgets;
pub(crate) use selection::FavoritesEditorState;
use selection::Tab;
use widgets::*;

/// 全文検索インデックスの on-disk サイズ (bytes) を集計する。
///
/// - `name_index_db`: お気に入り単位の名前索引 (SQLite)
/// - `fts_meta_db`: 管理メタ専用 DB (SQLite、status / mtime / size のみ)
/// - `fts_index_dir`: Tantivy インデックス (segment ファイル群の合計、原文 STORED 含む)
///
/// すべて `stat()` ベースなので数ミリ秒で完了する。ダイアログ表示中はファイル件数と
/// 同じ 1.5s 間隔で更新される (ingest で増えるので)。存在しないファイル /
/// ディレクトリは 0 扱い。
#[derive(Copy, Clone, Default)]
pub(crate) struct IndexDiskSizes {
    pub(crate) name_index_db: u64,
    pub(crate) fts_meta_db: u64,
    pub(crate) fts_index_dir: u64,
}

/// お気に入りごとの索引件数 (名前索引 / メタ索引) のスナップショット。
///
/// ダイアログ open 時に 1 回だけ計算してキャッシュする。毎フレーム数十回の
/// `COUNT(*)` を走らせないため。close 時に破棄。
///
/// - `name_counts[fav_id]`: search_index.db の当 favorite_root 配下のエントリ数
/// - `meta_counts[fav_id]`: 当 favorite 配下を所有する ID 集合の status=Ok 件数
/// - `name_total` / `meta_total`: 上記の合計 (索引サイズ表示用の総件数)
#[derive(Default, Clone)]
pub(crate) struct IndexFileCounts {
    pub(crate) name_counts: std::collections::HashMap<uuid::Uuid, u64>,
    pub(crate) meta_counts: std::collections::HashMap<uuid::Uuid, u64>,
    pub(crate) name_total: u64,
    pub(crate) meta_total: u64,
}

#[cfg(test)]
mod ownership_count_tests {
    use super::*;

    pub(super) fn progress_favorite(id: u128, path: &str) -> crate::settings::FavoriteEntry {
        crate::settings::FavoriteEntry {
            id: uuid::Uuid::from_u128(id),
            name: String::new(),
            path: path.into(),
            auto_index_metadata: true,
            auto_index_structure: false,
            auto_index_thumbs: false,
            idle_prepare_auto_tags: false,
            idle_prepare_captions: false,
            idle_prepare_range: crate::settings::IdlePrepareRange::All,
            auto_index_similar: false,
            cover_auto_crop: crate::settings::FavoriteCoverAutoCropPreference::FollowGlobal,
        }
    }

    #[test]
    fn metadata_progress_non_owner_tracks_owner_scan_and_completion() {
        let favorites = vec![
            progress_favorite(1, "c:/photos"),
            progress_favorite(2, "C:/PHOTOS"),
        ];
        let ownership = crate::metadata_ownership::metadata_ownership(&favorites, &[]);
        let mut stats = std::collections::HashMap::new();
        assert_eq!(
            metadata_progress_flags(&ownership, favorites[1].id, &stats),
            None
        );
        stats.insert(
            favorites[0].id,
            SupervisorStats {
                in_full_scan: true,
                ..SupervisorStats::default()
            },
        );
        assert_eq!(
            metadata_progress_flags(&ownership, favorites[1].id, &stats),
            Some(IndexScanState::Scanning)
        );
        stats.insert(
            favorites[0].id,
            SupervisorStats {
                initial_scan_done: true,
                ..SupervisorStats::default()
            },
        );
        assert_eq!(
            metadata_progress_flags(&ownership, favorites[1].id, &stats),
            Some(IndexScanState::Monitoring)
        );
    }

    #[test]
    fn metadata_progress_outer_waits_for_all_owners_and_ignores_other_roots() {
        let favorites = vec![
            progress_favorite(1, "c:/photos"),
            progress_favorite(2, "c:/photos/inner"),
            progress_favorite(3, "c:/other"),
        ];
        let ownership = crate::metadata_ownership::metadata_ownership(&favorites, &[]);
        let mut stats = std::collections::HashMap::from([
            (
                favorites[0].id,
                SupervisorStats {
                    initial_scan_done: true,
                    ..SupervisorStats::default()
                },
            ),
            (
                favorites[2].id,
                SupervisorStats {
                    in_full_scan: true,
                    ..SupervisorStats::default()
                },
            ),
        ]);
        assert_eq!(
            metadata_progress_flags(&ownership, favorites[0].id, &stats),
            None
        );
        stats.insert(favorites[1].id, SupervisorStats::default());
        assert_eq!(
            metadata_progress_flags(&ownership, favorites[0].id, &stats),
            Some(IndexScanState::Preparing)
        );
        stats.get_mut(&favorites[1].id).unwrap().in_full_scan = true;
        assert_eq!(
            metadata_progress_flags(&ownership, favorites[0].id, &stats),
            Some(IndexScanState::Scanning)
        );
        stats.insert(
            favorites[1].id,
            SupervisorStats {
                initial_scan_done: true,
                ..SupervisorStats::default()
            },
        );
        assert_eq!(
            metadata_progress_flags(&ownership, favorites[0].id, &stats),
            Some(IndexScanState::Monitoring)
        );
    }

    #[test]
    fn nested_and_duplicate_favorites_sum_filter_set_without_double_total() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::fts_meta::FtsMetaDb::open_at(&tmp.path().join("meta.db")).unwrap();
        let favorite = |id, root: &str| crate::settings::FavoriteEntry {
            id: uuid::Uuid::from_u128(id),
            name: String::new(),
            path: root.into(),
            auto_index_metadata: true,
            auto_index_structure: false,
            auto_index_thumbs: false,
            idle_prepare_auto_tags: false,
            idle_prepare_captions: false,
            idle_prepare_range: crate::settings::IdlePrepareRange::All,
            auto_index_similar: false,
            cover_auto_crop: crate::settings::FavoriteCoverAutoCropPreference::FollowGlobal,
        };
        let favorites = vec![
            favorite(1, "c:/photos"),
            favorite(2, "c:/photos/inner"),
            favorite(3, "C:/PHOTOS/INNER"),
        ];
        for (p, f) in [
            ("c:/photos/x.jpg", &favorites[0]),
            ("c:/photos/inner/y.jpg", &favorites[1]),
        ] {
            db.upsert_meta_ok(p, f.id, &f.path, crate::fts_index::IndexKind::Image, 1, 1)
                .unwrap();
        }
        let counts = collect_counts(None, Some(&db), &favorites, &[]);
        assert_eq!(counts.meta_counts[&favorites[0].id], 2);
        assert_eq!(counts.meta_counts[&favorites[1].id], 1);
        assert_eq!(counts.meta_counts[&favorites[2].id], 1);
        assert_eq!(counts.meta_total, 2);
    }
}

/// 全 favorite 分の件数を集計する。
///
/// **DB lock 1 回ずつで済む形** で取得する (`GROUP BY` 一括クエリ)。worker thread から
/// 呼ばれることを想定しており、UI スレッドで実行すると ingest と競合する。
///
/// クエリ自体は `LIKE` 等を使わず PK / 部分インデックスを単純スキャンするので、
/// 657k 行クラスでも数十 ms オーダーで完了する。
pub(crate) fn collect_counts(
    name_db: Option<&crate::search_index_db::SearchIndexDb>,
    meta_db: Option<&crate::fts_meta::FtsMetaDb>,
    favorites: &[crate::settings::FavoriteEntry],
    common_excluded: &[std::path::PathBuf],
) -> IndexFileCounts {
    let mut out = IndexFileCounts::default();
    let name_map = name_db
        .and_then(|db| db.count_grouped_by_favorite_root().ok())
        .unwrap_or_default();
    let meta_map = meta_db
        .and_then(|db| db.count_ok_grouped_by_favorite().ok())
        .unwrap_or_default();
    let ownership = crate::metadata_ownership::metadata_ownership(favorites, common_excluded);
    let mut name_roots = std::collections::HashSet::new();
    for f in favorites {
        let key = crate::search_index_db::normalize_path(&f.path);
        let n = name_map.get(&key).copied().unwrap_or(0);
        let m = ownership
            .filter_set(f.id)
            .iter()
            .map(|id| meta_map.get(id).copied().unwrap_or(0))
            .sum();
        out.name_counts.insert(f.id, n);
        out.meta_counts.insert(f.id, m);
        if name_roots.insert(key) {
            out.name_total += n;
        }
    }
    out.meta_total = meta_map.values().sum();
    out
}

/// 件数と同じ所有者集合で進捗を見る。同 root の非所有者は自分の supervisor を持たない。
fn metadata_progress_flags(
    ownership: &crate::metadata_ownership::MetadataOwnership,
    favorite_id: uuid::Uuid,
    stats: &std::collections::HashMap<uuid::Uuid, SupervisorStats>,
) -> Option<IndexScanState> {
    let owners = ownership.filter_set(favorite_id);
    if owners.is_empty() {
        return None;
    }
    let in_full_scan = owners
        .iter()
        .any(|id| stats.get(id).is_some_and(|s| s.in_full_scan));
    if in_full_scan {
        return Some(IndexScanState::Scanning);
    }
    let states: Option<Vec<_>> = owners
        .iter()
        .map(|id| stats.get(id).map(metadata_scan_state))
        .collect();
    states.map(|states| {
        // An outer favorite covers all owners: one unsuccessful Full must not
        // be hidden by another owner's successful scan or active watcher.
        for state in [
            IndexScanState::Failed,
            IndexScanState::Incomplete,
            IndexScanState::Stopped,
        ] {
            if states.contains(&state) {
                return state;
            }
        }
        if states.iter().all(|s| *s == IndexScanState::Monitoring) {
            IndexScanState::Monitoring
        } else {
            IndexScanState::Preparing
        }
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IndexScanState {
    Scanning,
    Preparing,
    Monitoring,
    Failed,
    Incomplete,
    Stopped,
}

fn metadata_scan_state(stats: &SupervisorStats) -> IndexScanState {
    if stats.in_full_scan {
        return IndexScanState::Scanning;
    }
    match stats.last_full_outcome {
        Some(FullScanOutcome::Failed) => IndexScanState::Failed,
        Some(FullScanOutcome::Incomplete) => IndexScanState::Incomplete,
        Some(FullScanOutcome::Stopped) => IndexScanState::Stopped,
        _ if stats.initial_scan_done => IndexScanState::Monitoring,
        _ => IndexScanState::Preparing,
    }
}

fn name_scan_state(stats: &crate::name_index_supervisor::NameIndexStats) -> IndexScanState {
    use crate::name_index_supervisor::NameFullScanOutcome;
    if stats.in_full_scan {
        return IndexScanState::Scanning;
    }
    match stats.last_full_scan {
        Some(NameFullScanOutcome::Failed) => IndexScanState::Failed,
        Some(NameFullScanOutcome::Cancelled) => IndexScanState::Stopped,
        _ if stats.initial_scan_done => IndexScanState::Monitoring,
        _ => IndexScanState::Preparing,
    }
}

pub(crate) fn compute_index_disk_sizes() -> IndexDiskSizes {
    let data_dir = crate::data_dir::get();
    let file_size =
        |p: &std::path::Path| -> u64 { std::fs::metadata(p).map(|m| m.len()).unwrap_or(0) };
    let dir_size = |p: &std::path::Path| -> u64 {
        let Ok(entries) = std::fs::read_dir(p) else {
            return 0;
        };
        entries
            .flatten()
            .filter_map(|e| e.metadata().ok())
            .filter(|m| m.is_file())
            .map(|m| m.len())
            .sum()
    };
    // SQLite は WAL / SHM も DB 本体のサイズに含める (実際のディスク使用量)
    let sqlite_size = |p: &std::path::Path| -> u64 {
        let mut total = file_size(p);
        let wal = p.with_extension(format!(
            "{}-wal",
            p.extension().and_then(|e| e.to_str()).unwrap_or("db")
        ));
        let shm = p.with_extension(format!(
            "{}-shm",
            p.extension().and_then(|e| e.to_str()).unwrap_or("db")
        ));
        total += file_size(&wal);
        total += file_size(&shm);
        total
    };
    IndexDiskSizes {
        name_index_db: sqlite_size(&data_dir.join("search_index.db")),
        fts_meta_db: sqlite_size(&data_dir.join("fts_meta.db")),
        fts_index_dir: dir_size(&data_dir.join("fts_index")),
    }
}

/// 進捗が動いている間の再描画間隔。進捗行・残り時間・件数は 100ms で流す。
const FAVORITES_EDITOR_ACTIVE_REPAINT: Duration = Duration::from_millis(100);
/// 何も動いていない間の再描画間隔。
///
/// トレードオフ: **バックグラウンド索引が動き出してから最初の行が出るまで最大 1 秒遅れる**。
/// 利用者は起動後の索引作成が終わるのを見るためにこのダイアログを数分開いたままにするので、
/// その間ずっと 10fps で起き続ける方 (ノート PC / タブレットの電池) が実害が大きい。
/// この遅れは backlog §1.62 で許容と判断した。
const FAVORITES_EDITOR_IDLE_REPAINT: Duration = Duration::from_secs(1);

/// 「お気に入り」ダイアログの中で、いま動いている (= 秒未満で見た目が変わる) もの。
///
/// ここに挙がっているものだけが速い再描画を要求できる。判断材料を 1 つの値にまとめて
/// おくことで、再描画間隔の決定者をこの module に 1 人だけにする。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FavoritesEditorActivity {
    /// メタ / 名前索引 supervisor の進捗行、または全体の残り時間が出ている。
    indexer_progress_visible: bool,
    /// 別バージョン索引が進行中 (走査 / 一覧反映待ち / 監視準備待ち)。
    similar_index_running: bool,
    /// 別バージョン索引の要約を worker が読込中 (`Preparing`、spinner 表示)。
    similar_summary_loading: bool,
}

impl FavoritesEditorActivity {
    fn any(self) -> bool {
        self.indexer_progress_visible || self.similar_index_running || self.similar_summary_loading
    }
}

/// 「お気に入り」ダイアログを開いている間の再描画間隔を決める。
fn favorites_editor_repaint_interval(activity: FavoritesEditorActivity) -> Duration {
    if activity.any() {
        FAVORITES_EDITOR_ACTIVE_REPAINT
    } else {
        FAVORITES_EDITOR_IDLE_REPAINT
    }
}

/// 別バージョン索引が進行中か。
///
/// `Degraded` / `Failed` は活動行を出すが、次の走査が始まるまで文言が変わらない終端状態
/// なので進行中には数えない (数えると、そのお気に入りがある限り速い再描画が止まらない)。
/// `Idle` は「まだ動き出していない」であって進行中ではない。
fn similar_index_is_running(progress: &crate::similar_index::IndexProgress) -> bool {
    use crate::similar_index::IndexProgress;
    matches!(
        progress,
        IndexProgress::Running(_)
            | IndexProgress::AwaitingArray(_)
            | IndexProgress::AwaitingWatch(_)
    )
}

struct EditorData {
    rows: Vec<[Option<IndexPresentation>; 3]>,
    idle: idle_tab::IdleView,
    startup_diag: Option<crate::indexer_manager::StartupDiag>,
    sizes: IndexDiskSizes,
    name_total: u64,
    meta_total: u64,
    similar_progress: Option<crate::similar_index::IndexProgress>,
    similar_summary: Option<crate::similar_index::IndexSummaryStatus>,
    maintenance: Option<crate::fts_integrity::MaintenanceState>,
    reconciling: bool,
    active: Vec<(String, String)>,
    total_eta: Option<String>,
    progressing: bool,
}
impl EditorData {
    fn similar_enabled(&self) -> bool {
        self.similar_progress.is_some()
    }
    /// A row can be waiting for its scan without a progress message or a remaining time.
    /// Include the row marks so the status line never contradicts the list.
    fn working(&self) -> bool {
        self.progressing
            || self
                .rows
                .iter()
                .flatten()
                .flatten()
                .any(|p| p.mark == Mark::Working)
    }
    fn footer(&self) -> String {
        if self.reconciling {
            "インデックス整合性チェック中… (起動時 reconciliation)".to_owned()
        } else if self.working() {
            format!(
                "索引を更新しています{}",
                self.total_eta
                    .as_ref()
                    .map(|eta| format!("  {eta}"))
                    .unwrap_or_default()
            )
        } else {
            "索引の作業はありません".to_owned()
        }
    }
}

impl App {
    pub(super) fn forget_favorite_tagger_model_presence(&mut self) {
        self.favorites_editor_state.model_presence = Default::default();
    }

    pub(super) fn forget_favorite_caption_model_presence(&mut self) {
        self.favorites_editor_state.caption_model_presence = Default::default();
    }

    fn close_favorites_editor(&mut self) {
        self.favorites_editor_state = Default::default();
        self.show_favorites_editor = false;
        self.favorite_delete_confirm = None;
        self.favorites_index_size_cache = None;
        self.favorites_index_count_cache = None;
        // Dropping the receiver retires the index count worker without joining.
        self.favorites_index_refresh_rx = None;
        self.favorites_total_eta_cache = None;
    }

    fn open_favorite_ai_preferences(&mut self, kind: crate::idle_prepare::decision::Kind) {
        use super::preferences::{PreferencesOpenRequest, PreferencesPage};
        if self.can_open_preferences_request() {
            self.close_favorites_editor();
            let page = match kind {
                crate::idle_prepare::decision::Kind::AutoTag => PreferencesPage::AiTagging,
                crate::idle_prepare::decision::Kind::Caption => PreferencesPage::AiCaption,
                crate::idle_prepare::decision::Kind::Thumbnail => unreachable!(),
            };
            self.open_preferences_request(PreferencesOpenRequest::page(page));
        }
    }

    pub(crate) fn show_favorites_editor_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_favorites_editor {
            self.favorites_editor_state = Default::default();
            return;
        }
        let order: Vec<_> = self
            .settings
            .favorites
            .iter()
            .map(|favorite| favorite.id)
            .collect();
        self.favorites_editor_state.reconcile(&order);
        let mut open = true;
        let cover_auto_crop_before = CoverAutoCropScope::from_settings(&self.settings);
        // 即時反映設計: OK/Cancel を廃止し、編集はその場で反映する。
        // チェックボックス / 表示名 / 並べ替え / 削除 / 一括操作 いずれも変更を
        // 検出したフレームで settings.save() と必要な index 側の副作用を走らせる。
        let mut close_requested = false;
        // このフレームで反映した差分を集めて、ループ後にまとめて apply する
        // (ループ中に self を再帰的に &mut 借りる回避)。
        let mut changes = Vec::new();
        let mut any_setting_dirty = false;
        let mut swap: Option<(usize, usize)> = None;
        let mut open_cache_creator = false;
        let mut open_ai_preferences = None;
        let (safe_rect, dialog_size, min_dialog_size) =
            favorites_editor_dialog_geometry(ctx.content_rect());
        let safe_size = safe_rect.size();
        let dialog_rect = egui::Rect::from_center_size(safe_rect.center(), dialog_size);
        let escape_pressed = self.dialog_escape_pressed(ctx);
        // save 後にトレイ checkmark を同期するかの判定材料。
        let old_pause_minimized = self.settings.pause_indexer_while_minimized;

        // 事前にインデクサ情報を取り出し (borrow 競合回避)
        let startup_diag = self.indexer_init.as_ref().map(|m| m.startup_diag());
        // インデックスサイズ + 件数キャッシュ。
        //
        // Codex 指摘 (2026-04): UI スレッドで `COUNT(*)` を N 回叩くと、毎回
        // SQLite connection mutex を取って ingest_worker (`upsert_meta_ok` /
        // `delete_paths`) や bulk indexer の writer が短時間待たされる。対策:
        //  1. 個別 COUNT を `GROUP BY favorite_id/favorite_root` の単一クエリに集約
        //     (DB lock 取得回数を 2N → 2 に削減)
        //  2. UI スレッドではなく worker thread で実行 (`favorites_index_refresh_rx`)
        //  3. 間隔を 5s に緩和 (リアルタイム性は不要、バッジで分かれば良い)
        const REFRESH: std::time::Duration = std::time::Duration::from_secs(5);
        // 直前の worker 結果が来ていれば回収する。
        if let Some(rx) = self.favorites_index_refresh_rx.as_ref() {
            match rx.try_recv() {
                Ok((counts, sizes)) => {
                    self.favorites_index_count_cache = Some((std::time::Instant::now(), counts));
                    self.favorites_index_size_cache = Some(sizes);
                    self.favorites_index_refresh_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.favorites_index_refresh_rx = None;
                }
            }
        }
        // 必要なら worker をスポーン (in-flight 中は重複起動しない)。
        let counts_stale = self
            .favorites_index_count_cache
            .as_ref()
            .map(|(t, _)| t.elapsed() >= REFRESH)
            .unwrap_or(true);
        let model_index_present = self.favorites_editor_state.model_index_present();
        let caption_model_index_present = self.favorites_editor_state.caption_model_index_present();
        if counts_stale && self.favorites_index_refresh_rx.is_none() {
            let name_db = self.search_index_db.as_ref().cloned();
            let meta_db = self.indexer_init.as_ref().map(|m| m.clone_fts_meta());
            let favorites = self.settings.favorites.clone();
            let common_excluded = vec![self.settings.books_root_path()];
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::Builder::new()
                .name("fav-index-counts".into())
                .spawn(move || {
                    let counts = collect_counts(
                        name_db.as_deref(),
                        meta_db.as_deref(),
                        &favorites,
                        &common_excluded,
                    );
                    let sizes = compute_index_disk_sizes();
                    let _ = tx.send((counts, sizes));
                })
                .ok();
            self.favorites_index_refresh_rx = Some(rx);
        }
        let tag_query = self.favorites_editor_state.begin_model_query();
        let caption_query = self.favorites_editor_state.begin_caption_model_query();
        if tag_query.is_some() || caption_query.is_some() {
            // Once per open and per addon change, independent of the counts.
            let data_dir = crate::data_dir::get();
            if let Err(error) = std::thread::Builder::new()
                .name("fav-model-presence".into())
                .spawn(move || {
                    if let Some(tx) = tag_query {
                        let _ = tx.send(crate::idle_prepare::ui_query::tagger_model_index_present(
                            &data_dir,
                        ));
                    }
                    if let Some(tx) = caption_query {
                        let _ = tx.send(
                            crate::idle_prepare::ui_query::caption_model_index_present(&data_dir),
                        );
                    }
                })
            {
                crate::logger::log(format!("favorite model query: {error}"));
            }
        }
        // 初回はキャッシュがまだ無いので、ブロックせずに空表示で進める
        // (worker が完了したら次フレームで反映される)。
        // ↓ 以降は `egui::Window::show` クロージャで `self.settings.favorites` を
        // 借用するので、キャッシュからは Copy 値だけ抜いて閉じこもらない形にする。
        let (name_total, meta_total) = self
            .favorites_index_count_cache
            .as_ref()
            .map(|(_, c)| (c.name_total, c.meta_total))
            .unwrap_or((0, 0));
        let row_counts: Vec<(u64, u64)> = {
            let cache = self.favorites_index_count_cache.as_ref().map(|(_, c)| c);
            self.settings
                .favorites
                .iter()
                .map(|fav| {
                    let n = cache
                        .and_then(|c| c.name_counts.get(&fav.id).copied())
                        .unwrap_or(0);
                    let m = cache
                        .and_then(|c| c.meta_counts.get(&fav.id).copied())
                        .unwrap_or(0);
                    (n, m)
                })
                .collect()
        };
        let reconciling = self
            .indexer_init
            .as_ref()
            .is_some_and(|m| m.is_reconciling());
        let maintenance = self.indexer_init.as_ref().map(|m| m.maintenance_state());
        let stats_by_id: std::collections::HashMap<uuid::Uuid, SupervisorStats> = self
            .indexer_init
            .as_ref()
            .map(|m| m.all_stats())
            .unwrap_or_default()
            .into_iter()
            .map(|v| (v.favorite_id, v.stats))
            .collect();
        let metadata_ownership = crate::metadata_ownership::metadata_ownership(
            &self.settings.favorites,
            &[self.settings.books_root_path()],
        );
        // 名前索引側の stats も同様に集める (名前索引 supervisor は App 直下管理)
        let name_stats_by_id: std::collections::HashMap<
            uuid::Uuid,
            crate::name_index_supervisor::NameIndexStats,
        > = self.name_index_stats_by_id();
        let similar_feature_enabled =
            favorites_editor_similar_controls_visible(self.similar_feature_capability());
        let similar_progress = similar_feature_enabled.then(|| self.similar_index_progress());
        let similar_summary = self
            .similar_index
            .as_ref()
            .filter(|_| similar_feature_enabled)
            .map(crate::similar_index::SimilarIndexManager::summary);
        // このダイアログの再描画間隔は 1 箇所でだけ決める (`Window::show` の後で 1 回だけ
        // `request_repaint_after` を呼ぶ)。ここで分かるのは「別バージョン索引の要約を
        // worker が読込中か」だけなので、それを記録して残りは描画中に埋める。
        let mut activity = FavoritesEditorActivity {
            similar_summary_loading: matches!(
                similar_summary,
                Some(crate::similar_index::IndexSummaryStatus::Preparing)
            ),
            ..FavoritesEditorActivity::default()
        };

        let mut active: Vec<(String, String)> = Vec::new();
        let mut all_etas: Vec<crate::indexer_progress::EtaSnapshot> = Vec::new();
        for fav in &self.settings.favorites {
            if let Some(s) = stats_by_id.get(&fav.id) {
                if let Some(msg) = s.current_activity.as_ref() {
                    active.push((format!("{} (メタ)", fav.name), msg.clone()));
                }
                if let Some(eta) = s.eta {
                    all_etas.push(eta);
                }
            }
            if let Some(s) = name_stats_by_id.get(&fav.id) {
                if let Some(msg) = s.current_activity.as_ref() {
                    active.push((format!("{} (名前)", fav.name), msg.clone()));
                }
                if let Some(eta) = s.eta {
                    all_etas.push(eta);
                }
            }
        }
        // 進捗行または残り時間が出ている間は「動いている」とみなす。`eta` は
        // 削除 / 取込フェーズでだけ入るので、行が無くても進行中のことがある。
        activity.indexer_progress_visible = !active.is_empty() || !all_etas.is_empty();
        if let Some(similar_progress) = similar_progress.as_ref() {
            // 別バージョン索引は「進行中か」で判定する。行の有無では判定しない
            // (`Degraded` / `Failed` は文言が止まったまま残る終端状態なので、
            //  行の有無で見るとダイアログを開いている限り速い再描画が続く)。
            activity.similar_index_running = similar_index_is_running(similar_progress);
            if let Some(message) =
                similar_index_progress_presentation(true, similar_progress).activity
            {
                active.push(("別バージョン".to_owned(), message));
            }
        }
        // 全体 ETA: 並列実行されているので「残り時間 = max(各 remaining_secs)」、
        // 「処理速度 = Σ(各 rate_per_sec)」。各 supervisor のサンプルがまだ
        // 揃っていなければ remaining_secs=None なので除外。
        //
        // 毎フレーム計算するとレートが 100ms 単位で振動して見づらいので、
        // **表示文字列を 1 秒間隔でキャッシュ** して値の更新頻度を下げる。
        const ETA_DISPLAY_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);
        let eta_stale = self
            .favorites_total_eta_cache
            .as_ref()
            .map(|(t, _)| t.elapsed() >= ETA_DISPLAY_INTERVAL)
            .unwrap_or(true);
        if eta_stale {
            self.favorites_total_eta_cache =
                Some((std::time::Instant::now(), aggregate_total_eta(&all_etas)));
        }
        let total_eta = self
            .favorites_total_eta_cache
            .as_ref()
            .and_then(|(_, s)| s.clone());
        let rows = self
            .settings
            .favorites
            .iter()
            .enumerate()
            .map(|(i, favorite)| {
                [
                    Some(scan_presentation(
                        favorite.auto_index_structure,
                        name_stats_by_id.get(&favorite.id).map(name_scan_state),
                        row_counts[i].0,
                    )),
                    Some(scan_presentation(
                        favorite.auto_index_metadata,
                        metadata_progress_flags(&metadata_ownership, favorite.id, &stats_by_id),
                        row_counts[i].1,
                    )),
                    similar_progress.as_ref().map(|progress| {
                        similar_presentation(favorite.auto_index_similar, progress)
                    }),
                ]
            })
            .collect();
        let data = EditorData {
            rows,
            idle: idle_tab::IdleView::read(self, model_index_present, caption_model_index_present),
            startup_diag,
            sizes: self.favorites_index_size_cache.unwrap_or_default(),
            name_total,
            meta_total,
            similar_progress,
            similar_summary,
            maintenance,
            reconciling,
            active,
            total_eta,
            progressing: activity.indexer_progress_visible || activity.similar_index_running,
        };
        egui::Window::new("お気に入り")
            .drag_area(egui::WindowDrag::Anywhere)
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_pos(dialog_rect.min)
            .default_size(dialog_size)
            .min_size(min_dialog_size)
            .max_size(safe_size)
            .constrain_to(safe_rect)
            .show(ctx, |ui| {
                open_ai_preferences = self.draw_favorites_editor_content(
                    ui,
                    &data,
                    &order,
                    &mut changes,
                    &mut any_setting_dirty,
                    &mut swap,
                    &mut open_cache_creator,
                    &mut close_requested,
                );
            });
        if escape_pressed
            && self.favorite_delete_confirm.is_none()
            && self.favorite_default_clear_confirm.is_none()
        {
            close_requested = true;
        }
        ctx.request_repaint_after(favorites_editor_repaint_interval(activity));

        // ── 削除確認 ────────────────────────────────────────────────
        if let Some(mut targets) = self.favorite_delete_confirm.take() {
            targets.retain(|id| self.settings.favorite_by_id(*id).is_some());
            if !targets.is_empty() {
                let mut close_confirm = false;
                let mut confirmed = false;
                let response = steady_modal(ctx, egui::Id::unique("favorite_delete_confirm_modal"))
                    .show(ctx, |ui| {
                        ui.set_min_width(420.0);
                        ui.heading("お気に入りを削除");
                        ui.add_space(8.0);
                        if let [id] = targets.as_slice() {
                            let favorite = self.settings.favorite_by_id(*id).expect("existing favorite");
                            ui.label(format!("「{}」をお気に入りから削除します。", favorite.name));
                            ui.add_space(2.0);
                            ui.label(
                                egui::RichText::new(favorite.path.to_string_lossy())
                                    .monospace()
                                    .weak(),
                            );
                        } else {
                            ui.set_max_width(500.0);
                            ui.label(format!("選んだ {} 件をお気に入りから削除します。", targets.len()));
                            ui.spacing_mut().scroll = super::non_overlapping_dialog_scroll_style(ui.spacing().scroll);
                            egui::ScrollArea::vertical()
                                .max_height(220.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    for id in &targets {
                                        let favorite = self.settings.favorite_by_id(*id).expect("existing favorite");
                                        ui.add(egui::Label::new(&favorite.name).wrap());
                                        ui.add(egui::Label::new(egui::RichText::new(favorite.path.to_string_lossy()).monospace().weak()).wrap());
                                    }
                                });
                        }
                        ui.add_space(8.0);
                        let removal_description = if similar_feature_enabled {
                            "コンテナ索引・アイテム索引・別バージョン索引・お気に入り標準設定・記憶した表示状態も解除されます。"
                        } else {
                            "コンテナ索引・アイテム索引・お気に入り標準設定・記憶した表示状態も解除されます。"
                        };
                        ui.label(
                            egui::RichText::new(removal_description)
                            .weak(),
                        );
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui.button("削除").clicked() {
                                confirmed = true;
                                close_confirm = true;
                            }
                            if ui.button("キャンセル").clicked() {
                                close_confirm = true;
                            }
                        });
                    });
                if confirmed {
                    changes.push(FavoriteChangeRequest {
                        targets,
                        change: FavoriteChange::Delete,
                    });
                } else if !close_confirm && !response.should_close() {
                    self.favorite_delete_confirm = Some(targets);
                }
            }
        }

        if let Some((a, b)) = swap {
            self.settings.favorites.swap(a, b);
            any_setting_dirty = true;
        }
        self.apply_favorite_editor_changes(ctx, changes, any_setting_dirty, cover_auto_crop_before);
        if old_pause_minimized != self.settings.pause_indexer_while_minimized {
            self.sync_tray_pause_check();
        }

        let current_order: Vec<_> = self
            .settings
            .favorites
            .iter()
            .map(|favorite| favorite.id)
            .collect();
        self.favorites_editor_state.reconcile(&current_order);
        if close_requested || !open {
            self.close_favorites_editor();
        } else if let Some(kind) = open_ai_preferences {
            self.open_favorite_ai_preferences(kind);
        }

        // サムネ一括作成ダイアログを起動 (「お気に入り」ダイアログと同じフレームで連続
        // 操作可能にするため、閉じる/閉じない は問わず後段で呼ぶ)。
        if open_cache_creator
            && self
                .cc
                .worker_active
                .load(std::sync::atomic::Ordering::Acquire)
        {
            self.cc.show = true;
            self.cc.running = true;
        } else if open_cache_creator {
            self.cc.checked = vec![false; self.settings.favorites.len()];
            self.cc.running = false;
            self.cc.result = None;
            self.cc.total.store(0, std::sync::atomic::Ordering::Relaxed);
            self.cc.done.store(0, std::sync::atomic::Ordering::Relaxed);
            self.cc
                .cache_size
                .store(0, std::sync::atomic::Ordering::Relaxed);
            self.cc
                .finished
                .store(false, std::sync::atomic::Ordering::Relaxed);
            *self.cc.current.lock().unwrap() = String::new();
            self.cc.show = true;
        }
    }
}

impl App {
    fn draw_favorites_editor_content(
        &mut self,
        ui: &mut egui::Ui,
        data: &EditorData,
        order: &[uuid::Uuid],
        changes: &mut Vec<FavoriteChangeRequest>,
        dirty: &mut bool,
        swap: &mut Option<(usize, usize)>,
        open_cache: &mut bool,
        close: &mut bool,
    ) -> Option<crate::idle_prepare::decision::Kind> {
        ui.spacing_mut().scroll = super::non_overlapping_dialog_scroll_style(ui.spacing().scroll);
        let size = ui.available_size();
        let rect = ui.allocate_exact_size(size, egui::Sense::hover()).0;
        let tabs = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), 32.0));
        let footer =
            egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 36.0), rect.max);
        let body = egui::Rect::from_min_max(
            egui::pos2(rect.left(), tabs.bottom() + 6.0),
            egui::pos2(rect.right(), footer.top() - 6.0),
        );
        let mut tab_ui = child(ui, tabs, "tabs");
        tab_ui.horizontal(|ui| {
            for (tab, label) in [
                (Tab::Favorites, "お気に入りごとの設定"),
                (Tab::Index, "索引と常駐"),
                (Tab::Idle, "空き時間の用意"),
            ] {
                let response = ui.add(
                    egui::Button::selectable(self.favorites_editor_state.tab == tab, label)
                        .frame_when_inactive(true),
                );
                if response.clicked() {
                    self.favorites_editor_state.tab = tab;
                }
                if self.favorites_editor_state.tab == tab {
                    ui.painter().line_segment(
                        [response.rect.left_bottom(), response.rect.right_bottom()],
                        egui::Stroke::new(2.0, ui.visuals().selection.stroke.color),
                    );
                }
            }
            if let Some(message) = data.maintenance.and_then(maintenance_message) {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(message).color(ui.visuals().error_fg_color),
                    )
                    .truncate(),
                )
                .on_hover_text(message);
            }
        });
        ui.painter().line_segment(
            [tabs.left_bottom(), tabs.right_bottom()],
            ui.visuals().widgets.noninteractive.bg_stroke,
        );
        let mut body_ui = child(ui, body, "body");
        let mut open_ai_preferences = None;
        match self.favorites_editor_state.tab {
            Tab::Favorites => {
                let left_width = (body.width() - 390.0 - 14.0)
                    .min(508.0)
                    .max((body.width() * 0.30).min(180.0));
                let left =
                    egui::Rect::from_min_size(body.min, egui::vec2(left_width, body.height()));
                let right =
                    egui::Rect::from_min_max(egui::pos2(left.right() + 14.0, body.top()), body.max);
                ui.painter().line_segment(
                    [
                        egui::pos2(left.right() + 7.0, body.top()),
                        egui::pos2(left.right() + 7.0, body.bottom()),
                    ],
                    ui.visuals().widgets.noninteractive.bg_stroke,
                );
                list::draw_list(
                    &mut child(&mut body_ui, left, "left"),
                    self,
                    data,
                    order,
                    swap,
                );
                let targets = self.favorites_editor_state.targets(order);
                right::draw_right(
                    &mut child(&mut body_ui, right, "right"),
                    self,
                    data,
                    &targets,
                    changes,
                    dirty,
                    open_cache,
                );
            }
            Tab::Index => index_tab::draw_index_tab(&mut body_ui, self, data, dirty),
            Tab::Idle => {
                open_ai_preferences = idle_tab::draw_global(&mut body_ui, self, &data.idle, changes)
            }
        }
        *close |= draw_editor_footer(ui, footer, data);
        open_ai_preferences
    }
}

fn draw_editor_footer(ui: &mut egui::Ui, footer: egui::Rect, data: &EditorData) -> bool {
    ui.painter().line_segment(
        [footer.left_top(), footer.right_top()],
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
    let inner = footer.shrink2(egui::vec2(0.0, 4.0));
    let mut foot = child(ui, inner, "footer");
    let status = data.footer();
    text(
        &mut foot,
        slot(inner, 0.0, inner.width() - 83.0),
        egui::RichText::new(&status).weak().size(DETAIL_TEXT),
    )
    .on_hover_text(&status);
    let close = slot(inner, inner.width() - 78.0, 78.0);
    button_at(&mut foot, close, "close", true, "閉じる").clicked()
}

fn favorite_cover_auto_crop_label(
    preference: FavoriteCoverAutoCropPreference,
    global_enabled: bool,
) -> String {
    if preference == FavoriteCoverAutoCropPreference::FollowGlobal {
        format!(
            "全体設定に従う（現在: {}）",
            if global_enabled { "オン" } else { "オフ" }
        )
    } else {
        preference.label().to_owned()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SimilarIndexProgressTone {
    Weak,
    Pending,
    Complete,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SimilarIndexProgressPresentation {
    inline_label: &'static str,
    inline_tone: SimilarIndexProgressTone,
    activity: Option<String>,
}

fn similar_index_progress_presentation(
    enabled: bool,
    progress: &crate::similar_index::IndexProgress,
) -> SimilarIndexProgressPresentation {
    use crate::similar_index::{IndexProgress, IndexStage};

    let activity = match progress {
        IndexProgress::Running(progress) => {
            let stage = match progress.stage {
                IndexStage::Opening => "準備中",
                IndexStage::Scanning => "画像を確認中",
                IndexStage::Pruning => "更新内容を整理中",
            };
            let mut message = match progress.stage {
                IndexStage::Opening => stage.to_owned(),
                IndexStage::Scanning => format!(
                    "{stage}  確認済み {} 件（発見済み {} 件・総数未確定）",
                    format_count(progress.report.processed),
                    format_count(progress.report.discovered)
                ),
                IndexStage::Pruning => format!(
                    "{stage}  確認済み {} 件（発見済み {} 件）",
                    format_count(progress.report.processed),
                    format_count(progress.report.discovered)
                ),
            };
            if let Some(path) = &progress.current_path {
                message.push_str(&format!("  {}", path.display()));
            }
            Some(message)
        }
        IndexProgress::AwaitingArray(_) => Some("検索用一覧へ反映中".to_owned()),
        IndexProgress::AwaitingWatch(_) => Some("フォルダー監視の準備待ち".to_owned()),
        IndexProgress::Degraded { reason, .. } => {
            Some(format!("更新未完了: {}", reason.user_message()))
        }
        IndexProgress::Failed(error) => Some(format!("失敗: {error}")),
        IndexProgress::Idle | IndexProgress::Complete(_) | IndexProgress::Cancelled(_) => None,
    };

    let (inline_label, inline_tone) = if !enabled {
        ("—", SimilarIndexProgressTone::Weak)
    } else {
        match progress {
            IndexProgress::Running(_) | IndexProgress::AwaitingArray(_) => {
                ("作成中", SimilarIndexProgressTone::Pending)
            }
            IndexProgress::AwaitingWatch(_) => ("監視準備中", SimilarIndexProgressTone::Pending),
            IndexProgress::Failed(_) => ("作成失敗", SimilarIndexProgressTone::Error),
            IndexProgress::Degraded { .. } => ("更新未完了", SimilarIndexProgressTone::Error),
            IndexProgress::Idle => ("起動中", SimilarIndexProgressTone::Pending),
            IndexProgress::Complete(_) => ("監視中", SimilarIndexProgressTone::Complete),
            IndexProgress::Cancelled(_) => ("中断", SimilarIndexProgressTone::Pending),
        }
    };

    SimilarIndexProgressPresentation {
        inline_label,
        inline_tone,
        activity,
    }
}

fn draw_background_indexer_activity_row(ui: &mut egui::Ui, name: &str, message: &str) {
    ui.label(
        egui::RichText::new(format!("  {name}: {message}"))
            .size(11.0)
            .monospace()
            .color(ui.visuals().weak_text_color()),
    )
    .on_hover_text(format!("{name}: {message}"));
}

fn favorites_editor_similar_controls_visible(
    capability: crate::similar_index::SimilarFeatureCapability,
) -> bool {
    capability.is_enabled()
}

#[cfg(test)]
mod similar_control_visibility_tests {
    use super::favorites_editor_similar_controls_visible;
    use crate::settings::FavoriteEntry;
    use crate::similar_index::SimilarFeatureCapability;
    use std::path::PathBuf;

    #[test]
    fn list_and_setting_similar_controls_share_capability_without_mutating_saved_value() {
        let mut favorite = FavoriteEntry::new("before".to_owned(), PathBuf::from(r"C:\saved"));
        favorite.auto_index_similar = true;
        let controls_visible =
            favorites_editor_similar_controls_visible(SimilarFeatureCapability::Paused);

        assert!(
            !controls_visible,
            "list and setting controls are both suppressed"
        );
        favorite.name = "after".to_owned();
        assert!(
            favorite.auto_index_similar,
            "editing another visible field preserves the hidden saved flag"
        );
        assert!(favorites_editor_similar_controls_visible(
            SimilarFeatureCapability::Enabled
        ));
        assert!(favorites_editor_similar_controls_visible(
            crate::similar_index::PRODUCT_SIMILAR_FEATURE_CAPABILITY
        ));
    }
}

fn draw_similar_index_summary(
    ui: &mut egui::Ui,
    status: &crate::similar_index::IndexSummaryStatus,
    progress: &crate::similar_index::IndexProgress,
) {
    use crate::similar_index::IndexSummaryStatus;

    match status {
        IndexSummaryStatus::NoIndex => {
            if !matches!(
                progress,
                crate::similar_index::IndexProgress::Running(_)
                    | crate::similar_index::IndexProgress::AwaitingWatch(_)
                    | crate::similar_index::IndexProgress::AwaitingArray(_)
            ) {
                ui.label(
                    egui::RichText::new("  別バージョン: 索引なし")
                        .size(11.0)
                        .color(ui.visuals().weak_text_color()),
                );
            }
        }
        IndexSummaryStatus::Preparing => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    egui::RichText::new("別バージョン索引の情報を読込中")
                        .size(11.0)
                        .color(ui.visuals().weak_text_color()),
                );
            });
        }
        IndexSummaryStatus::Ready(summary) => {
            let updated =
                crate::app::format_details_timestamp(summary.completed_at_unix_secs, true);
            let updated = if updated.is_empty() {
                "不明"
            } else {
                &updated
            };
            ui.label(
                egui::RichText::new(format!(
                    "  別バージョン（前回完了）: {} 件 / 最終更新 {updated}",
                    format_count(summary.registered_items),
                ))
                .size(11.0)
                .monospace()
                .color(ui.visuals().weak_text_color()),
            );
            draw_similar_failure_breakdown(
                ui,
                "前回完了時に",
                summary.password_required_pdfs,
                summary.corrupt_containers,
                summary.zero_page_containers,
                summary.decode_failures,
                summary.io_failures,
            );
        }
        IndexSummaryStatus::Failed(error) => {
            ui.label(
                egui::RichText::new(format!(
                    "  別バージョン索引の情報を読み込めませんでした: {error}"
                ))
                .size(11.0)
                .color(ui.visuals().error_fg_color),
            );
        }
    }
}

fn draw_similar_index_current_failures(
    ui: &mut egui::Ui,
    progress: &crate::similar_index::IndexProgress,
) {
    let current_report = match progress {
        crate::similar_index::IndexProgress::Running(running) => Some(&running.report),
        crate::similar_index::IndexProgress::AwaitingWatch(report)
        | crate::similar_index::IndexProgress::AwaitingArray(report)
        | crate::similar_index::IndexProgress::Degraded { report, .. } => Some(report),
        _ => None,
    };
    if let Some(report) = current_report {
        draw_similar_failure_breakdown(
            ui,
            "今回",
            report.password_required_pdfs,
            report.corrupt_containers,
            report.zero_page_containers,
            report.decode_failures,
            report.io_failures,
        );
    }
}

fn draw_similar_failure_breakdown(
    ui: &mut egui::Ui,
    run_label: &str,
    password_required_pdfs: u64,
    corrupt_containers: u64,
    zero_page_containers: u64,
    decode_failures: u64,
    io_failures: u64,
) {
    ui.label(
        egui::RichText::new(format!(
            "    {run_label}確認できなかった項目: パスワード付き PDF {} / 破損した本 {} / 0 ページ {} / 画像の読込失敗 {} / ファイル操作の失敗 {}",
            format_count(password_required_pdfs),
            format_count(corrupt_containers),
            format_count(zero_page_containers),
            format_count(decode_failures),
            format_count(io_failures),
        ))
        .size(11.0)
        .color(ui.visuals().weak_text_color()),
    );
}

fn favorites_editor_dialog_geometry(
    content_rect: egui::Rect,
) -> (egui::Rect, egui::Vec2, egui::Vec2) {
    let safe_rect = content_rect.shrink2(egui::vec2(16.0, 16.0));
    let safe_size = safe_rect.size();
    let dialog_size = egui::vec2(1060.0, 620.0).min(safe_size);
    let min_dialog_size = egui::vec2(660.0, 350.0).min(safe_size);
    (safe_rect, dialog_size, min_dialog_size)
}

/// 全 supervisor の `EtaSnapshot` を統合し、「残り XX:XX (NN件/秒)」表記を返す。
///
/// 各索引は **並列に** 走るので:
/// - 残り時間 = `max(各 remaining_secs)` (一番遅いやつが律速)
/// - 処理速度 = `Σ(各 rate_per_sec)` (合計スループット)
///
/// `remaining_secs` がまだ算出できていない (= サンプル不足) ものは除外する。
/// 全部除外で空集合になったら None。
fn aggregate_total_eta(etas: &[crate::indexer_progress::EtaSnapshot]) -> Option<String> {
    let max_remaining = etas.iter().filter_map(|e| e.remaining_secs).max()?;
    let total_rate: f64 = etas.iter().map(|e| e.rate_per_sec).sum();
    let hms = crate::indexer_progress::format_eta_hms(max_remaining);
    Some(format!("[残り {hms} ({:.0}件/秒)]", total_rate))
}

// ── チェックボックス右側の状態インライン表示ヘルパー ──────────────────────

/// 名前索引・メタ索引共通の状態表示。
///
/// Typed Full outcome takes precedence over the startup/display completion flag.
/// A watcher starting does not prove that the last Full succeeded.
/// `None` = supervisor 未登録 (= 起動直後)。
///
/// `file_count > 0` のときは末尾に `(123,456件)` を付ける。
fn maintenance_message(state: crate::fts_integrity::MaintenanceState) -> Option<&'static str> {
    use crate::fts_integrity::MaintenanceState;
    match state {
        MaintenanceState::Ready => None,
        MaintenanceState::RebuildOnRestart => {
            Some("アイテム索引の更新に失敗しました。次回起動時に索引を作り直します。")
        }
        MaintenanceState::RebuildRequestFailed => {
            Some("アイテム索引の更新と再構築予約に失敗しました。診断ログを確認してください。")
        }
    }
}

#[cfg(test)]
mod tests;
