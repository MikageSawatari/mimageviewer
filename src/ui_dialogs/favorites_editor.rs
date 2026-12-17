//! 「お気に入り」ダイアログ (v0.8.0 で旧 `favorites_editor` + `index_manager` を統合)。
//!
//! 1 つのダイアログで:
//! - 表示名 / 並べ替え / 削除
//! - 名前索引 / メタ索引の ON/OFF
//! - 別バージョン索引の ON/OFF
//! - メタ索引の初期スキャン状態 (✅ 完了 / ⏳ スキャン中)
//! - サムネイル一括作成ダイアログの起動
//!
//! を扱う。旧 2 つのダイアログを別にしていた頃は「フラグは A で切り替え、状態は B で
//! 見る」という導線で分かりにくかったため 1 本化した。
//!
//! 索引メンテナンスは変更監視と起動時の確認で自動同期する。
//! 終了中の変更の確認を省く設定でも「今すぐ確認」で全索引へ手動確認を要求できる。

use std::time::Duration;

use eframe::egui;

use crate::app::App;
use crate::cover_auto_crop::CoverAutoCropScope;
use crate::indexer_supervisor::{FullScanOutcome, SupervisorStats};
use crate::settings::FavoriteCoverAutoCropPreference;
use crate::ui_helpers::{format_bytes, format_count, truncate_name};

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

impl App {
    pub(crate) fn show_favorites_editor_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_favorites_editor {
            return;
        }
        let mut open = true;
        let cover_auto_crop_before = CoverAutoCropScope::from_settings(&self.settings);
        let global_cover_auto_crop = self.settings.thumb_cover_auto_crop;
        // 即時反映設計: OK/Cancel を廃止し、編集はその場で反映する。
        // チェックボックス / 表示名 / 並べ替え / 削除 / 一括操作 いずれも変更を
        // 検出したフレームで settings.save() と必要な index 側の副作用を走らせる。
        let mut close_requested = false;
        // このフレームで反映した差分を集めて、ループ後にまとめて apply する
        // (ループ中に self を再帰的に &mut 借りる回避)。
        let mut name_index_toggles: Vec<(uuid::Uuid, std::path::PathBuf, bool)> = Vec::new();
        let mut meta_index_toggles: Vec<(uuid::Uuid, bool)> = Vec::new();
        let mut similar_index_toggles: Vec<(std::path::PathBuf, bool)> = Vec::new();
        let mut favorite_default_toggles: Vec<(uuid::Uuid, String, bool)> = Vec::new();
        let mut favorite_view_resets: Vec<uuid::Uuid> = Vec::new();
        let mut favorite_view_reload_needed = false;
        let mut any_setting_dirty = false;
        let mut swap: Option<(usize, usize)> = None;
        let mut remove: Option<usize> = None;
        let mut favorite_removed = false;
        let mut open_cache_creator = false;
        let has_favorites = !self.settings.favorites.is_empty();
        let (safe_rect, dialog_size, min_dialog_size) =
            favorites_editor_dialog_geometry(ctx.content_rect(), has_favorites);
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

        egui::Window::new("お気に入り").drag_area(egui::WindowDrag::Anywhere)
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_pos(dialog_rect.min)
            .default_size(dialog_size)
            .min_size(min_dialog_size)
            .max_size(safe_size)
            .constrain_to(safe_rect)
            .show(ctx, |ui| {
                // タイトルバー以外の本文は単一の ScrollArea にまとめる。一覧や
                // インデクサへ別の縦スクロールを持たせると、下部操作へ到達しづらく
                // wheel の所有先も分かりにくくなるため、本文全体で 1 本だけにする。
                //
                // 本文は右端まで使う表 (操作列の「削除」ボタンが右端に来る) なので、
                // floating bar の予約幅を確保しないとバーが最右列へ重なる。共通 style は
                // 一覧の表示面積を優先して予約幅 0 なので、このダイアログで局所適用する。
                ui.spacing_mut().scroll = super::non_overlapping_dialog_scroll_style(ui.spacing().scroll);
                let body_height = ui.available_height().max(1.0);
                egui::ScrollArea::vertical().scroll_source(egui::scroll_area::ScrollSource { drag: egui::scroll_area::DragScroll::Always, ..Default::default() })
                    .id_salt("favorites_editor_body_scroll")
                    .auto_shrink([false, false])
                    .max_height(body_height)
                    .show(ui, |ui| {
                        ui.set_min_width((safe_size.x - 40.0).clamp(1.0, 944.0));

                // ── 起動時整合性チェック (インデクサが有効なら表示) ──
                if reconciling {
                    ui.label(
                        egui::RichText::new(
                            "📋 インデックス整合性チェック中… (起動時 reconciliation)",
                        )
                        .color(ui.visuals().warn_fg_color)
                        .size(11.0),
                    );
                    ui.add_space(2.0);
                }
                if let Some(diag) = startup_diag {
                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("🚀 起動時の整合性チェック:")
                                    .strong()
                                    .size(11.0),
                            );
                            ui.label(
                                egui::RichText::new(format!("{} ms", diag.reconciliation_ms))
                                    .monospace()
                                    .size(11.0),
                            )
                            .on_hover_text(
                                "起動直後に走る reconciliation の所要時間。\n\
                                 Tantivy writer 競合を避けるため同期実行。通常 < 100ms。",
                            );
                            ui.separator();
                            ui.label(
                                egui::RichText::new(format!("I/O 並列度: {}", diag.io_permits))
                                    .size(11.0)
                                    .color(ui.visuals().weak_text_color()),
                            )
                            .on_hover_text(
                                "環境設定「インデクサの速度プロファイル」で変更可。\n\
                                 1=省電力 / 2=標準 / 4=高速",
                            );
                        });

                        // インデックスのディスク使用量とファイル件数。直前の refresh 区間で
                        // 計算済み (1.5s 間隔)。close 時に両方破棄。
                        let sizes = self.favorites_index_size_cache.unwrap_or_default();
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("💾 インデックスサイズ:")
                                    .size(11.0)
                                    .color(ui.visuals().weak_text_color()),
                            );
                            ui.label(
                                egui::RichText::new(format!(
                                    "コンテナ索引 {} ({}件)",
                                    format_bytes(sizes.name_index_db),
                                    format_count(name_total)
                                ))
                                .size(11.0)
                                .color(ui.visuals().weak_text_color()),
                            )
                            .on_hover_text(
                                format!("コンテナ索引のディスク使用量 (WAL/SHM 込み) と総件数。\n\
                                 お気に入り配下のフォルダ / ZIP / PDF を名前で横断検索{GlobalFavSearch_suffix}。", GlobalFavSearch_suffix = self.keymap.ui_chord_label(crate::keymap::KeyAction::GlobalFavSearch).map(|key| format!(" ({key})")).unwrap_or_default()),
                            );
                            ui.separator();
                            ui.label(
                                egui::RichText::new(format!(
                                    "アイテム索引 {} + {} ({}件)",
                                    format_bytes(sizes.fts_meta_db),
                                    format_bytes(sizes.fts_index_dir),
                                    format_count(meta_total)
                                ))
                                .size(11.0)
                                .color(ui.visuals().weak_text_color()),
                            )
                            .on_hover_text(
                                format!("アイテム索引のディスク使用量 (WAL/SHM 込み)。\n\
                                 お気に入り配下の画像 / PDF / 動画を、ファイル名・タグ・\n\
                                 EXIF・AI プロンプト等で横断検索{GlobalMetadataSearch_suffix}。", GlobalMetadataSearch_suffix = self.keymap.ui_chord_label(crate::keymap::KeyAction::GlobalMetadataSearch).map(|key| format!(" ({key})")).unwrap_or_default()),
                            );
                        });
                    });
                    ui.add_space(4.0);
                }

                // ── タスクトレイ常駐の導線 (v0.9) ──────────────
                // 起動時スキャンの頁にこの案内を置いて、「スキャンが重い → トレイ常駐で
                // 回避できる」という導線を自然に見せる。環境設定にも同じ項目があるが、
                // 環境設定は項目数が多く発見しにくいため、ここに重複して置くのは意図的。
                ui.group(|ui| {
                    ui.label(
                        egui::RichText::new(
                            "アプリケーションを終了するとファイルの変更監視も停止します。\
                             終了する代わりにタスクトレイに常駐すると、\
                             起動がスムーズになります。",
                        )
                        .size(11.0)
                        .color(ui.visuals().weak_text_color()),
                    );
                    let tray_before = self.settings.minimize_to_tray_on_close;
                    if ui
                        .checkbox(
                            &mut self.settings.minimize_to_tray_on_close,
                            "アプリを閉じる代わりに、タスクトレイに常駐する \
                             (タスクトレイアイコンから終了できます)",
                        )
                        .changed()
                    {
                        any_setting_dirty = true;
                        // チェックを入れた瞬間に案内ダイアログを出す (毎回表示)。
                        if !tray_before && self.settings.minimize_to_tray_on_close {
                            self.show_tray_enabled_notice = true;
                        }
                    }
                    if self.settings.minimize_to_tray_on_close {
                        ui.add_space(2.0);
                        if ui
                            .checkbox(
                                &mut self.settings.pause_indexer_while_minimized,
                                "常駐中はインデックス更新を一時停止する \
                                 (他アプリの I/O 負荷を抑えたいときに)",
                            )
                            .on_hover_text(
                                "ON にすると、ウィンドウを閉じてトレイに入った後は\n\
                                 初回スキャンも notify-rs 経由の更新も行いません。\n\
                                 ウィンドウを開くと自動で再開し、溜まっていた変更を\n\
                                 順次処理します。OFF でも常駐中は I/O 並列度が\n\
                                 自動で 1 に絞られるので、他アプリへの影響は抑えられます。",
                            )
                            .changed()
                        {
                            any_setting_dirty = true;
                        }
                    }
                });
                ui.add_space(4.0);
                if crate::ui_helpers::draw_offline_change_scan_setting(
                    ui, &mut self.settings.skip_offline_change_scan,
                ).changed() {
                    any_setting_dirty = true;
                }
                if crate::ui_helpers::draw_index_full_check_button(ui).clicked() {
                    self.request_index_full_check();
                }
                if let Some(maintenance) = maintenance {
                    draw_fts_maintenance_state(ui, maintenance);
                }
                ui.add_space(4.0);

                if self.settings.favorites.is_empty() {
                    ui.label("お気に入りはまだ登録されていません。");
                    ui.add_space(4.0);
                } else {
                    let indexing_description = if similar_feature_enabled {
                        format!("お気に入りは以下を索引化して、コンテナ検索{GlobalFavSearch_suffix} ・\
                         アイテム検索{GlobalMetadataSearch_suffix} と別バージョン検索ができます。\
                         チェックを入れた項目はこの場で 1 回全走査し、以降は\
                         ファイルの変更監視で自動更新します。起動時の確認は上の設定で選べます。", GlobalFavSearch_suffix = self.keymap.ui_chord_label(crate::keymap::KeyAction::GlobalFavSearch).map(|key| format!(" ({key})")).unwrap_or_default(), GlobalMetadataSearch_suffix = self.keymap.ui_chord_label(crate::keymap::KeyAction::GlobalMetadataSearch).map(|key| format!(" ({key})")).unwrap_or_default())
                    } else {
                        format!("お気に入りは以下を索引化して、コンテナ検索{GlobalFavSearch_suffix} ・\
                         アイテム検索{GlobalMetadataSearch_suffix} ができます。\
                         チェックを入れた項目はこの場で 1 回全走査し、以降は\
                         ファイルの変更監視で自動更新します。起動時の確認は上の設定で選べます。", GlobalFavSearch_suffix = self.keymap.ui_chord_label(crate::keymap::KeyAction::GlobalFavSearch).map(|key| format!(" ({key})")).unwrap_or_default(), GlobalMetadataSearch_suffix = self.keymap.ui_chord_label(crate::keymap::KeyAction::GlobalMetadataSearch).map(|key| format!(" ({key})")).unwrap_or_default())
                    };
                    ui.label(
                        egui::RichText::new(indexing_description)
                        .weak()
                        .size(11.0),
                    );
                    ui.add_space(6.0);

                    let n = self.settings.favorites.len();
                    egui::ScrollArea::horizontal()
                        .id_salt("fav_edit_grid_horizontal")
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                    egui::Grid::new("fav_edit_grid")
                        .striped(true)
                        .num_columns(if similar_feature_enabled { 10 } else { 9 })
                        .spacing([8.0, 4.0])
                        .show(ui, |ui| {
                                    // ── ヘッダ (状態は各索引列にインライン) ──
                                    ui.label(egui::RichText::new("番号").strong())
                                        .on_hover_text(
                                            "操作カスタマイズの「お気に入り1を開く」などで使う順番です。",
                                        );
                                    let name_label = ui.label(egui::RichText::new("表示名").strong());
                                    ui.label(egui::RichText::new("パス").strong());
                                    let standard_label = ui.label(
                                        egui::RichText::new("標準設定を分ける").strong(),
                                    )
                                    .on_hover_text(
                                        "このお気に入り専用の標準設定を持たせます",
                                    );
                                    ui.label(egui::RichText::new("表示状態").strong())
                                        .on_hover_text("このお気に入りに自動記憶した表示状態");
                                    let cover_auto_crop_label = ui
                                        .label(egui::RichText::new("表紙の自動切り出し").strong())
                                        .on_hover_text("綴じ方向などは環境設定の値を使います");
                                    let structure_index_label = ui.label(egui::RichText::new(format!("コンテナ索引{GlobalFavSearch_suffix}", GlobalFavSearch_suffix = self.keymap.ui_chord_label(crate::keymap::KeyAction::GlobalFavSearch).map(|key| format!(" ({key})")).unwrap_or_default())).strong())
                                        .on_hover_text(
                                            "フォルダ / ZIP / PDF を名前で横断検索\n\
                                         ✅ 監視中 = Full 完了または確認省略後の監視\n\
                                         ⚠ 作成失敗 = 最後の Full が失敗 / ⏳ = 作成中",
                                        );
                                    let metadata_index_label = ui.label(egui::RichText::new(format!("アイテム索引{GlobalMetadataSearch_suffix}", GlobalMetadataSearch_suffix = self.keymap.ui_chord_label(crate::keymap::KeyAction::GlobalMetadataSearch).map(|key| format!(" ({key})")).unwrap_or_default())).strong())
                                        .on_hover_text(
                                            "画像 / PDF / 動画をファイル名・タグ・EXIF・\n\
                                         AI プロンプト等で横断検索\n\
                                         ✅ 監視中 = Full 完了または確認省略後の監視\n\
                                         ⚠ 作成失敗 = 最後の Full が失敗\n\
                                         ⏳ スキャン中 = アクティブスキャン実行中",
                                        );
                                    let similar_index_label = if similar_feature_enabled {
                                        Some(ui.label(
                                            egui::RichText::new("別バージョン索引").strong(),
                                        )
                                        .on_hover_text(
                                            "表示中の画像と同じ絵の別バージョンを検索\n\
                                             ✅ 監視中 = 初回作成完了 + ファイルの変更を追従\n\
                                             ⏳ 作成中 = バックグラウンドで画像を確認中",
                                        ).id)
                                    } else {
                                        None
                                    };
                                    ui.label(egui::RichText::new("操作").strong());
                                    ui.end_row();

                                    // 名前索引 supervisor の進捗テキストはダイアログ下部の
                                    // 「バックグラウンドインデクサ」セクションで表示する。

                                    // ── 各行 ──
                                    for i in 0..n {
                                        let fav_id = self.settings.favorites[i].id;
                                        let fav_path = self.settings.favorites[i].path.clone();

                                        ui.label(
                                            egui::RichText::new((i + 1).to_string())
                                                .monospace()
                                                .weak(),
                                        );

                                        // 表示名 (編集可能) — 変更を検出したら即 save
                                        let name_resp = crate::ime_focus::add_sized_singleline(
                                            ui,
                                            egui::vec2(100.0, 20.0),
                                            &mut self.settings.favorites[i].name,
                                            None,
                                            |edit| edit,
                                        ).labelled_by(name_label.id);
                                        if name_resp.changed() {
                                            any_setting_dirty = true;
                                        }

                                        // パス (読み取り専用)
                                        let path_str = fav_path.to_string_lossy().to_string();
                                        ui.label(
                                            egui::RichText::new(truncate_name(&path_str, 40))
                                                .monospace()
                                                .weak(),
                                        )
                                        .on_hover_text(&path_str);

                                        // お気に入り標準: favorite_params 行の有無が ON/OFF。
                                        let favorite_name =
                                            self.settings.favorites[i].name.clone();
                                        let mut separate_standard = self
                                            .adjustment_favorite_params
                                            .contains_key(&fav_id);
                                        let standard_resp =
                                            ui.checkbox(&mut separate_standard, "")
                                                .labelled_by(standard_label.id);
                                        if standard_resp.changed() {
                                            favorite_default_toggles.push((
                                                fav_id,
                                                favorite_name.clone(),
                                                separate_standard,
                                            ));
                                        }
                                        standard_resp.on_hover_text(format!(
                                            "お気に入り「{favorite_name}」に、このお気に入り専用の標準設定を持たせます"
                                        ));

                                        if self.favorite_view_states.contains_key(&fav_id) {
                                            if ui.button("リセット").clicked() {
                                                favorite_view_resets.push(fav_id);
                                            }
                                        } else {
                                            ui.weak("未記憶");
                                        }

                                        if draw_favorite_cover_auto_crop_combo(
                                            ui,
                                            fav_id,
                                            &mut self.settings.favorites[i].cover_auto_crop,
                                            global_cover_auto_crop,
                                            cover_auto_crop_label.id,
                                        ) {
                                            any_setting_dirty = true;
                                        }

                                        // 名前索引: チェック + 状態インライン
                                        ui.horizontal(|ui| {
                                            let struct_resp = ui.checkbox(
                                                &mut self.settings.favorites[i]
                                                    .auto_index_structure,
                                                "",
                                            ).labelled_by(structure_index_label.id);
                                            if struct_resp.changed() {
                                                let new_val =
                                                    self.settings.favorites[i].auto_index_structure;
                                                name_index_toggles.push((
                                                    fav_id,
                                                    fav_path.clone(),
                                                    new_val,
                                                ));
                                                any_setting_dirty = true;
                                            }
                                            let name_on =
                                                self.settings.favorites[i].auto_index_structure;
                                            draw_state_inline(
                                                ui,
                                                name_on,
                                                name_stats_by_id
                                                    .get(&fav_id)
                                                    .map(name_scan_state),
                                                row_counts[i].0,
                                            );
                                        });

                                        // メタデータ索引: チェック + 状態インライン
                                        ui.horizontal(|ui| {
                                            let meta_resp = ui.checkbox(
                                                &mut self.settings.favorites[i].auto_index_metadata,
                                                "",
                                            ).labelled_by(metadata_index_label.id);
                                            if meta_resp.changed() {
                                                let new_val =
                                                    self.settings.favorites[i].auto_index_metadata;
                                                meta_index_toggles.push((fav_id, new_val));
                                                any_setting_dirty = true;
                                            }
                                            let meta_on =
                                                self.settings.favorites[i].auto_index_metadata;
                                            draw_state_inline(
                                                ui,
                                                meta_on,
                                                metadata_progress_flags(
                                                    &metadata_ownership,
                                                    fav_id,
                                                    &stats_by_id,
                                                ),
                                                row_counts[i].1,
                                            );
                                        });

                                        if similar_feature_enabled {
                                            // 別バージョン索引: チェック + 全体 worker の状態。
                                            ui.horizontal(|ui| {
                                                let similar_resp = ui.checkbox(
                                                    &mut self.settings.favorites[i]
                                                        .auto_index_similar,
                                                    "",
                                                ).labelled_by(similar_index_label.expect(
                                                    "enabled similar feature has a column label",
                                                ));
                                                if similar_resp.changed() {
                                                    similar_index_toggles.push((
                                                        fav_path.clone(),
                                                        self.settings.favorites[i]
                                                            .auto_index_similar,
                                                    ));
                                                    any_setting_dirty = true;
                                                }
                                                draw_similar_state_inline(
                                                    ui,
                                                    self.settings.favorites[i]
                                                        .auto_index_similar,
                                                    similar_progress.as_ref().expect(
                                                        "enabled similar feature has progress",
                                                    ),
                                                );
                                            });
                                        }

                                        // 操作 (↑ ↓ 削除)
                                        ui.horizontal(|ui| {
                                            let up_en = i > 0;
                                            let dn_en = i + 1 < n;
                                            if ui
                                                .add_enabled(up_en, egui::Button::new("↑"))
                                                .clicked()
                                            {
                                                swap = Some((i - 1, i));
                                            }
                                            if ui
                                                .add_enabled(dn_en, egui::Button::new("↓"))
                                                .clicked()
                                            {
                                                swap = Some((i, i + 1));
                                            }
                                            if ui.button("削除").clicked() {
                                                self.favorite_delete_confirm = Some(fav_id);
                                            }
                                        });
                                        ui.end_row();
                                    }
                        });
                        });

                    // ── 一括操作 (チェックボックスの一括 ON/OFF のみ) ──
                    // 変化した favorite だけ toggle リストに積んで、ループ後にまとめて
                    // 副作用 (supervisor sync / name bulk 起動 / cleanup) を走らせる。
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("一括操作:").weak());
                        if ui.button("コンテナ 全ON").clicked() {
                            for f in &mut self.settings.favorites {
                                if !f.auto_index_structure {
                                    f.auto_index_structure = true;
                                    name_index_toggles.push((f.id, f.path.clone(), true));
                                    any_setting_dirty = true;
                                }
                            }
                        }
                        if ui.button("コンテナ 全OFF").clicked() {
                            for f in &mut self.settings.favorites {
                                if f.auto_index_structure {
                                    f.auto_index_structure = false;
                                    name_index_toggles.push((f.id, f.path.clone(), false));
                                    any_setting_dirty = true;
                                }
                            }
                        }
                        if ui.button("アイテム 全ON").clicked() {
                            for f in &mut self.settings.favorites {
                                if !f.auto_index_metadata {
                                    f.auto_index_metadata = true;
                                    meta_index_toggles.push((f.id, true));
                                    any_setting_dirty = true;
                                }
                            }
                        }
                        if ui.button("アイテム 全OFF").clicked() {
                            for f in &mut self.settings.favorites {
                                if f.auto_index_metadata {
                                    f.auto_index_metadata = false;
                                    meta_index_toggles.push((f.id, false));
                                    any_setting_dirty = true;
                                }
                            }
                        }
                        if similar_feature_enabled {
                            if ui.button("別バージョン 全ON").clicked() {
                                for f in &mut self.settings.favorites {
                                    if !f.auto_index_similar {
                                        f.auto_index_similar = true;
                                        similar_index_toggles.push((f.path.clone(), true));
                                        any_setting_dirty = true;
                                    }
                                }
                            }
                            if ui.button("別バージョン 全OFF").clicked() {
                                for f in &mut self.settings.favorites {
                                    if f.auto_index_similar {
                                        f.auto_index_similar = false;
                                        similar_index_toggles.push((f.path.clone(), false));
                                        any_setting_dirty = true;
                                    }
                                }
                            }
                        }
                    });

                    // ── サムネイル一括作成 (I/O が重いため手動バルクのみの位置付け) ──
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui
                            .button("🖼 サムネを一括作成…")
                            .on_hover_text(
                                "サムネイル一括作成ダイアログを開きます。お気に入り配下\n\
                                 全画像のサムネを先回り生成してキャッシュに保存します\n\
                                 (I/O 量が大きいため手動実行のみ)。",
                            )
                            .clicked()
                        {
                            open_cache_creator = true;
                        }
                    });

                    // ── バックグラウンドインデクサのライブ進捗 ──
                    // メタ索引 supervisor (walker/ingest) と名前索引バルクの両方を
                    // まとめて列挙する。完了済み or アイドルは current_activity が None
                    // なので空欄になる (= 全アイドル)。
                    //
                    // 表示領域は固定高さの ScrollArea にしてある。これは notify-rs が
                    // 別プロセスのファイルコピー等を細かく拾うと、行が一瞬出ては消える
                    // 振動でダイアログ全体の高さが揺れていたため (2026-04 ユーザー指摘)。
                    // 行数によらず常に同じ高さを確保し、内側だけスクロールする。
                    // 個別の (label, message) と、進行中の全 EtaSnapshot を集める。
                    // ETA は集約して全体の残り時間として 1 つだけ表示する (個別 ETA は
                    // パス truncate に巻き込まれて見にくいため、ユーザー指摘で外した)。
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
                    const ETA_DISPLAY_INTERVAL: std::time::Duration =
                        std::time::Duration::from_secs(1);
                    let eta_stale = self
                        .favorites_total_eta_cache
                        .as_ref()
                        .map(|(t, _)| t.elapsed() >= ETA_DISPLAY_INTERVAL)
                        .unwrap_or(true);
                    if eta_stale {
                        self.favorites_total_eta_cache =
                            Some((std::time::Instant::now(), aggregate_total_eta(&all_etas)));
                    }
                    let total_eta_text = self
                        .favorites_total_eta_cache
                        .as_ref()
                        .and_then(|(_, s)| s.clone());
                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("🔄 バックグラウンドインデクサ")
                                .size(11.0)
                                .color(ui.visuals().warn_fg_color),
                        );
                        if let Some(t) = total_eta_text {
                            ui.label(
                                egui::RichText::new(format!("  {t}"))
                                    .size(11.0)
                                    .color(ui.visuals().warn_fg_color),
                            )
                            .on_hover_text(
                                "進行中インデクサ全体の残り時間と処理速度。\n\
                                 残り時間は最も時間がかかる索引のもの (並列実行)、\n\
                                 速度は全索引の合計。",
                            );
                        }
                    });
                    if active.is_empty() {
                        ui.label(
                            egui::RichText::new("  (アイドル)")
                                .size(11.0)
                                .color(ui.visuals().weak_text_color()),
                        );
                    } else {
                        for (name, msg) in &active {
                            draw_background_indexer_activity_row(ui, name, msg);
                        }
                    }
                    if let (Some(summary), Some(progress)) =
                        (similar_summary.as_ref(), similar_progress.as_ref())
                    {
                        draw_similar_index_summary(ui, summary, progress);
                    }
                    // ライブ更新の再描画要求はここでは出さない。間隔は
                    // `favorites_editor_repaint_interval` が決め、`Window::show` の後で
                    // 1 フレームに 1 回だけ要求する。
                }

                if escape_pressed && self.favorite_delete_confirm.is_none() {
                    close_requested = true;
                }

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("閉じる").clicked() {
                        close_requested = true;
                    }
                });
                    });
            });

        // ライブ更新: このダイアログが開いている間の再描画要求は、ここ 1 箇所だけで出す。
        // 進捗が動いている間は従来どおり 100ms。何も動いていない間は 1 秒へ落とす。
        // 「active が空でも notify-rs が動き出した瞬間に拾う」という元の意図は保つが、
        // 動き出しに気付くまで最大 1 秒遅れることは許容する (backlog §1.62)。
        ctx.request_repaint_after(favorites_editor_repaint_interval(activity));

        // お気に入り編集には「現在のページ」が無い。ON の種と OFF 後の比較先は
        // どちらも共通標準に固定する。
        for (favorite_id, favorite_name, enabled) in favorite_default_toggles {
            if enabled {
                let seed = self.settings.global_preset.clone();
                self.create_favorite_specific_default(favorite_id, &favorite_name, seed);
            } else {
                let fallback = self.settings.global_preset.clone();
                self.request_favorite_specific_default_clear(favorite_id, favorite_name, fallback);
            }
        }
        for favorite_id in favorite_view_resets {
            favorite_view_reload_needed |=
                self.reset_favorite_view_state_without_reload(favorite_id);
        }

        // ── 削除確認 ────────────────────────────────────────────────
        if let Some(fav_id) = self.favorite_delete_confirm {
            let target = self
                .settings
                .favorites
                .iter()
                .find(|fav| fav.id == fav_id)
                .map(|fav| (fav.name.clone(), fav.path.clone()));
            if let Some((name, path)) = target {
                let mut close_confirm = false;
                let mut confirmed = false;
                let response = egui::Modal::new(egui::Id::unique("favorite_delete_confirm_modal"))
                    .show(ctx, |ui| {
                        ui.set_min_width(420.0);
                        ui.heading("お気に入りを削除");
                        ui.add_space(8.0);
                        ui.label(format!("「{name}」をお気に入りから削除します。"));
                        ui.add_space(2.0);
                        ui.label(
                            egui::RichText::new(path.to_string_lossy())
                                .monospace()
                                .weak(),
                        );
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
                    remove = self
                        .settings
                        .favorites
                        .iter()
                        .position(|fav| fav.id == fav_id);
                }
                if close_confirm || response.should_close() {
                    self.favorite_delete_confirm = None;
                }
            } else {
                self.favorite_delete_confirm = None;
            }
        }

        // ── スワップ / 削除 / フラグ変更を反映 ──
        // 並び替えは副作用なし (UI 順の入れ替えだけ)。削除は supervisor drop と
        // 索引データのクリーンアップが必要。
        if let Some((a, b)) = swap {
            self.settings.favorites.swap(a, b);
            any_setting_dirty = true;
        }
        if let Some(i) = remove
            && self.admit_book_append_followup_mutation()
        {
            // 削除対象の favorite の索引データもクリーンアップする。
            // (フラグが OFF なら副作用なしなので害はない。ON→削除でも正しく掃除される。)
            let removed = self.settings.favorites.remove(i);
            favorite_removed = true;
            if removed.auto_index_structure {
                name_index_toggles.push((removed.id, removed.path.clone(), false));
            }
            if removed.auto_index_metadata {
                meta_index_toggles.push((removed.id, false));
            }
            // 旧版で OFF 後に残った行も含め、favorite 自体の削除では常に掃除を要求する。
            // 他の ON favorite と範囲が重なる行は SimilarDb 側が保持する。
            if similar_feature_enabled {
                similar_index_toggles.push((removed.path.clone(), false));
            }
            // 補正のお気に入り標準も即時に掃除する (次回起動時の prune_favorite_params
            // を待たない)。これで削除直後にフォルダを再訪したとき、残像の favorite 標準が
            // 効いたまま、という不整合を避ける。
            self.clear_favorite_default(removed.id);
            favorite_view_reload_needed |=
                self.remove_favorite_view_state_without_reload(removed.id);
            any_setting_dirty = true;
        }

        // ── フラグ変更の副作用をまとめて実行 ──
        // 名前索引: true→false は DB 即クリア、false→true は bulk 起動 (冪等)
        for (fav_id, path, new_on) in &name_index_toggles {
            self.apply_favorite_name_index_change(*fav_id, path, *new_on);
        }
        // メタ索引: 副作用は内部で sync_with_favorites を呼ぶので、複数変更があれば
        // 最後に 1 回呼ばれる形でよい。ただし OFF→ON で supervisor を spawn する
        // タイミングは 1 回で十分なので最後の 1 つだけ反映してもよいが、素直に
        // ループしてもコストは少ない (sync はほぼ idempotent)。
        for (fav_id, new_on) in &meta_index_toggles {
            self.apply_favorite_meta_index_change(*fav_id, *new_on);
        }
        for (path, new_on) in &similar_index_toggles {
            self.apply_favorite_similar_index_change(path, *new_on);
        }
        if favorite_removed {
            // A paused similar-only favorite has no toggle side effect, but the shared metadata
            // manager still owns the canonical favorite snapshot.
            self.sync_shared_favorite_indexers();
        }

        // 並び替え / 削除 / 名前編集のみだった場合も save を走らせる
        if any_setting_dirty {
            self.settings.save();
            // 「常駐中はインデックス更新を一時停止する」が変わっていたら、トレイメニューの
            // checkmark も同期する (環境設定ダイアログの同項目と同じ経路)。
            if old_pause_minimized != self.settings.pause_indexer_while_minimized {
                self.sync_tray_pause_check();
            }
        }
        if cover_auto_crop_before != CoverAutoCropScope::from_settings(&self.settings) {
            // This reload also reflects an active favorite view's removal. Starting its
            // order refresh first would immediately supersede it with the same scan.
            self.apply_file_type_visibility_change(ctx);
        } else if favorite_view_reload_needed {
            self.apply_sort_change_reload();
        }

        if close_requested || !open {
            self.show_favorites_editor = false;
            self.favorite_delete_confirm = None;
            self.favorites_index_size_cache = None;
            self.favorites_index_count_cache = None;
            // 走行中の worker は drop で rx を切るだけ。worker は send 後に
            // 自然終了するので join は不要 (重い処理は DB COUNT のみ)。
            self.favorites_index_refresh_rx = None;
            self.favorites_total_eta_cache = None;
        }

        // サムネ一括作成ダイアログを起動 (「お気に入り」ダイアログと同じフレームで連続
        // 操作可能にするため、閉じる/閉じない は問わず後段で呼ぶ)。
        if open_cache_creator {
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

fn draw_favorite_cover_auto_crop_combo(
    ui: &mut egui::Ui,
    favorite_id: uuid::Uuid,
    preference: &mut FavoriteCoverAutoCropPreference,
    global_enabled: bool,
    label_id: egui::Id,
) -> bool {
    let before = *preference;
    egui::ComboBox::from_id_salt(("favorite_cover_auto_crop", favorite_id))
        .selected_text(favorite_cover_auto_crop_label(*preference, global_enabled))
        .show_ui(ui, |ui| {
            for &choice in FavoriteCoverAutoCropPreference::all() {
                ui.selectable_value(
                    preference,
                    choice,
                    favorite_cover_auto_crop_label(choice, global_enabled),
                );
            }
        })
        .response
        .labelled_by(label_id)
        .on_hover_text("綴じ方向などは環境設定の値を使います");
    *preference != before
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
                ("⏳ 作成中", SimilarIndexProgressTone::Pending)
            }
            IndexProgress::AwaitingWatch(_) => ("⏳ 監視準備中", SimilarIndexProgressTone::Pending),
            IndexProgress::Failed(_) => ("⚠ 作成失敗", SimilarIndexProgressTone::Error),
            IndexProgress::Degraded { .. } => ("⚠ 更新未完了", SimilarIndexProgressTone::Error),
            IndexProgress::Idle => ("⏳ 起動中", SimilarIndexProgressTone::Pending),
            IndexProgress::Complete(_) => ("✅ 監視中", SimilarIndexProgressTone::Complete),
            IndexProgress::Cancelled(_) => ("⚠ 中断", SimilarIndexProgressTone::Pending),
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
        egui::RichText::new(format!("  {}: {}", name, truncate_name(message, 100),))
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
    fn row_and_bulk_similar_controls_share_capability_without_mutating_saved_value() {
        let mut favorite = FavoriteEntry::new("before".to_owned(), PathBuf::from(r"C:\saved"));
        favorite.auto_index_similar = true;
        let controls_visible =
            favorites_editor_similar_controls_visible(SimilarFeatureCapability::Paused);

        assert!(
            !controls_visible,
            "row and bulk controls are both suppressed"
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
    has_favorites: bool,
) -> (egui::Rect, egui::Vec2, egui::Vec2) {
    let safe_rect = content_rect.shrink2(egui::vec2(16.0, 16.0));
    let safe_size = safe_rect.size();
    let preferred_height = if has_favorites { 800.0 } else { 420.0 };
    let dialog_size = egui::vec2(1180.0, preferred_height).min(safe_size);
    let min_dialog_size = egui::vec2(820.0, 420.0).min(safe_size);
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
fn draw_state_inline(ui: &mut egui::Ui, on: bool, state: Option<IndexScanState>, file_count: u64) {
    if !on {
        ui.label(
            egui::RichText::new("—")
                .size(11.0)
                .color(ui.visuals().weak_text_color()),
        );
        return;
    }
    const YELLOW: egui::Color32 = egui::Color32::from_rgb(200, 170, 60);
    const GREEN: egui::Color32 = egui::Color32::from_rgb(100, 170, 100);
    let (label, color) = match state {
        None => ("⏳ 起動中", YELLOW),
        Some(IndexScanState::Scanning) => ("⏳ スキャン中", YELLOW),
        Some(IndexScanState::Monitoring) => ("✅ 監視中", GREEN),
        Some(IndexScanState::Preparing) => ("⏳ 準備中", YELLOW),
        Some(IndexScanState::Failed) => ("⚠ 作成失敗", ui.visuals().error_fg_color),
        Some(IndexScanState::Incomplete) => ("⚠ 確認未完了", ui.visuals().warn_fg_color),
        Some(IndexScanState::Stopped) => ("確認中止", YELLOW),
    };
    let text = if file_count == 0 {
        label.to_string()
    } else {
        format!("{label} ({}件)", format_count(file_count))
    };
    ui.label(egui::RichText::new(text).size(11.0).color(color));
}

fn draw_fts_maintenance_state(ui: &mut egui::Ui, state: crate::fts_integrity::MaintenanceState) {
    use crate::fts_integrity::MaintenanceState;
    let message = match state {
        MaintenanceState::Ready => return,
        MaintenanceState::RebuildOnRestart => {
            "⚠ アイテム索引の更新に失敗しました。次回起動時に索引を作り直します。"
        }
        MaintenanceState::RebuildRequestFailed => {
            "⚠ アイテム索引の更新と再構築予約に失敗しました。診断ログを確認してください。"
        }
    };
    ui.label(egui::RichText::new(message).color(ui.visuals().error_fg_color));
}

fn draw_similar_state_inline(
    ui: &mut egui::Ui,
    on: bool,
    progress: &crate::similar_index::IndexProgress,
) {
    const YELLOW: egui::Color32 = egui::Color32::from_rgb(200, 170, 60);
    const GREEN: egui::Color32 = egui::Color32::from_rgb(100, 170, 100);
    let presentation = similar_index_progress_presentation(on, progress);
    let color = match presentation.inline_tone {
        SimilarIndexProgressTone::Weak => ui.visuals().weak_text_color(),
        SimilarIndexProgressTone::Pending => YELLOW,
        SimilarIndexProgressTone::Complete => GREEN,
        SimilarIndexProgressTone::Error => ui.visuals().error_fg_color,
    };
    ui.label(
        egui::RichText::new(presentation.inline_label)
            .size(11.0)
            .color(color),
    );
}

#[cfg(test)]
mod tests {
    use super::{
        SimilarIndexProgressPresentation, SimilarIndexProgressTone,
        draw_background_indexer_activity_row, draw_similar_state_inline,
        favorites_editor_dialog_geometry, similar_index_progress_presentation,
    };

    fn editor_harness(
        app: crate::app::AppTestEnvForTest,
    ) -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
        crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                |root_ui, app: &mut crate::app::AppTestEnvForTest| {
                    app.show_favorites_editor_dialog(&root_ui.ctx().clone());
                },
                app,
            )
    }

    #[test]
    fn favorite_cover_auto_crop_delete_active_view_starts_one_order_refresh() {
        use crate::settings::{
            FavoriteCoverAutoCropPreference, FavoriteEntry, FavoriteViewState, SortOrder,
        };
        use egui_kittest::kittest::Queryable;

        // Both removal effects together, then the view-state-only sibling route.
        for preference in [
            FavoriteCoverAutoCropPreference::Off,
            FavoriteCoverAutoCropPreference::FollowGlobal,
        ] {
            let mut app = crate::app::setup_app_for_test();
            let root = app.tmp.path().join("active-favorite");
            std::fs::create_dir_all(&root).unwrap();
            for name in ["a.png", "b.png"] {
                image::RgbaImage::from_pixel(2, 2, image::Rgba([80, 120, 160, 255]))
                    .save(root.join(name))
                    .unwrap();
            }
            app.settings.sort_order = SortOrder::Numeric;
            app.settings.remember_favorite_view_state = true;
            app.settings.thumb_cover_auto_crop = true;
            let mut favorite = FavoriteEntry::new("active".into(), root.clone());
            favorite.cover_auto_crop = preference;
            let favorite_id = favorite.id;
            let mut view = FavoriteViewState::from_settings(&app.settings);
            view.sort_order = SortOrder::FileNameDesc;
            app.favorite_view_states.insert(favorite_id, view);
            app.settings.favorites = vec![favorite];
            app.load_folder_and_finish_for_test(root);
            app.finish_page_identity_preparation_for_test();
            assert_eq!(app.settings.active_favorite_view_id(), Some(favorite_id));
            assert_eq!(app.settings.sort_order, SortOrder::FileNameDesc);
            let before = app.current_view_order_refresh_start_count_for_test();
            app.show_favorites_editor = true;
            app.favorite_delete_confirm = Some(favorite_id);
            let mut harness = editor_harness(app);
            harness.run_steps(3);
            // The last Delete belongs to the foreground confirmation modal.
            harness.get_all_by_label("削除").last().unwrap().click();
            harness.run_steps(3);
            assert!(harness.state().settings.favorites.is_empty());
            assert!(
                !harness
                    .state()
                    .favorite_view_states
                    .contains_key(&favorite_id)
            );
            assert_eq!(harness.state().settings.active_favorite_view_id(), None);
            assert_eq!(harness.state().settings.sort_order, SortOrder::Numeric);
            assert_eq!(
                harness
                    .state()
                    .current_view_order_refresh_start_count_for_test(),
                before + 1,
                "favorite removal must coalesce its view and crop reloads"
            );
            assert!(harness.state().view_order_refresh_scan_pending());
            harness.state_mut().show_favorites_editor = false;
            let ctx = harness.ctx.clone();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while harness.state().view_order_refresh_scan_pending() {
                harness
                    .state_mut()
                    .poll_current_view_order_refresh_for_test(&ctx);
                assert!(
                    std::time::Instant::now() < deadline,
                    "favorite delete reload did not finish"
                );
                std::thread::yield_now();
            }
            harness
                .state_mut()
                .finish_page_identity_preparation_for_test();
            assert_eq!(
                harness
                    .state()
                    .current_view_order_refresh_start_count_for_test(),
                before + 1
            );
            let db = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
            assert!(db.load_into_settings().unwrap().favorites.is_empty());
        }
    }

    #[test]
    fn favorite_cover_auto_crop_small_editor_reaches_all_row_actions_and_close() {
        use crate::settings::{FavoriteCoverAutoCropPreference, FavoriteEntry};
        use egui_kittest::kittest::{NodeT, Queryable};

        let mut app = crate::app::setup_app_for_test();
        for row in 0..6 {
            let mut favorite = FavoriteEntry::new(
                format!("長い表示名のライブラリ {row}"),
                app.tmp.path().join(format!(
                    "long-library-root/photographs-and-books-with-a-long-path/collection-{row}/scanned-albums"
                )),
            );
            favorite.cover_auto_crop = FavoriteCoverAutoCropPreference::all()[row % 3];
            app.settings.favorites.push(favorite);
        }
        app.show_favorites_editor = true;
        let mut harness = editor_harness(app);
        harness.run_steps(3);
        for label in [
            "標準設定を分ける".to_owned(),
            format!(
                "コンテナ索引{GlobalFavSearch_suffix}",
                GlobalFavSearch_suffix = harness
                    .state()
                    .keymap
                    .ui_chord_label(crate::keymap::KeyAction::GlobalFavSearch)
                    .map(|key| format!(" ({key})"))
                    .unwrap_or_default()
            ),
            format!(
                "アイテム索引{GlobalMetadataSearch_suffix}",
                GlobalMetadataSearch_suffix = harness
                    .state()
                    .keymap
                    .ui_chord_label(crate::keymap::KeyAction::GlobalMetadataSearch)
                    .map(|key| format!(" ({key})"))
                    .unwrap_or_default()
            ),
            "別バージョン索引".to_owned(),
        ] {
            assert_eq!(
                harness
                    .get_all_by_label(&label)
                    .filter(|node| node.accesskit_node().role() == egui::accesskit::Role::CheckBox)
                    .count(),
                6,
                "every row checkbox must be named by its column: {label}"
            );
        }
        let (safe_rect, _, _) = favorites_editor_dialog_geometry(harness.ctx.content_rect(), true);
        let first_action_before = harness.get_all_by_label("削除").next().unwrap().rect();
        assert!(
            first_action_before.right() > safe_rect.right(),
            "fixture must need horizontal scrolling"
        );
        for row in 0..6 {
            harness
                .get_all_by_label("削除")
                .nth(row)
                .unwrap()
                .scroll_to_me();
            harness.run_steps(3);
            let action = harness.get_all_by_label("削除").nth(row).unwrap();
            assert!(
                safe_rect.contains_rect(action.rect()),
                "row {row} action must be reachable"
            );
        }
        let first_action_after = harness.get_all_by_label("削除").next().unwrap().rect();
        assert!(
            first_action_after.left() < first_action_before.left(),
            "action column must scroll horizontally"
        );
        // An action in the rightmost column remains usable after both axes have scrolled.
        harness.get_all_by_label("削除").last().unwrap().click();
        harness.run_steps(3);
        assert!(harness.state().favorite_delete_confirm.is_some());
        harness
            .get_by_role_and_label(egui::accesskit::Role::Button, "キャンセル")
            .click();
        harness.run_steps(3);
        assert!(harness.state().favorite_delete_confirm.is_none());
        assert_eq!(harness.state().settings.favorites.len(), 6);
        harness
            .get_by_role_and_label(egui::accesskit::Role::Button, "閉じる")
            .scroll_to_me();
        harness.run_steps(3);
        let close = harness.get_by_role_and_label(egui::accesskit::Role::Button, "閉じる");
        assert!(safe_rect.contains_rect(close.rect()));
        close.click();
        harness.run_steps(3);
        assert!(!harness.state().show_favorites_editor);
    }

    #[test]
    fn favorite_cover_auto_crop_combo_saves_and_reloads_loaded_books_with_scoped_requests() {
        use crate::grid_item::{GridItem, ThumbnailState};
        use crate::settings::{FavoriteCoverAutoCropPreference, FavoriteEntry};
        use egui_kittest::kittest::Queryable;
        use std::sync::{Arc, Condvar, Mutex};

        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("cover-crop-books");
        let inside = root.join("inside");
        let outside = root.join("outside");
        for path in [&inside, &outside] {
            std::fs::create_dir_all(path).unwrap();
            image::RgbaImage::from_pixel(2, 2, image::Rgba([80, 120, 160, 255]))
                .save(path.join("page.png"))
                .unwrap();
        }
        app.settings.thumb_cover_auto_crop = true;
        app.settings.thumb_cover_auto_crop_folders = true;
        app.settings.favorites = vec![FavoriteEntry::new("inside".into(), inside.clone())];
        app.load_folder_and_finish_for_test(root.clone());
        app.finish_page_identity_preparation_for_test();
        assert!(!app.sidecar_restore_active());
        assert_eq!(app.items.len(), 2);
        app.show_favorites_editor = true;
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                |root_ui, app: &mut crate::app::AppTestEnvForTest| {
                    app.show_favorites_editor_dialog(&root_ui.ctx().clone());
                },
                app,
            );
        harness.run_steps(3);
        let texture = harness.ctx.load_texture(
            "favorite-cover-before-change",
            egui::ColorImage::new([2, 2], vec![egui::Color32::RED; 4]),
            egui::TextureOptions::LINEAR,
        );
        let previous_texture = texture.id();
        for thumbnail in &mut harness.state_mut().thumbnails {
            *thumbnail = ThumbnailState::loaded_raster(
                texture.clone(),
                crate::thumb_loader::ThumbLoadOrigin::UpgradeableCache,
                false,
                2,
                crate::source_coverage::SourceCoverage::FullSource,
                Some((2, 2)),
                None,
            );
        }
        let generation = harness.state().items_generation;
        assert!(
            harness
                .state()
                .thumbnails
                .iter()
                .all(|thumbnail| { matches!(thumbnail, ThumbnailState::Loaded { .. }) })
        );
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "表紙の自動切り出し")
            .scroll_to_me();
        harness.run_steps(3);
        let combo =
            harness.get_by_role_and_label(egui::accesskit::Role::ComboBox, "表紙の自動切り出し");
        let (safe_rect, _, _) = favorites_editor_dialog_geometry(harness.ctx.content_rect(), true);
        assert!(safe_rect.contains_rect(combo.rect()));
        assert_eq!(
            combo.value().as_deref(),
            Some("全体設定に従う（現在: オン）")
        );
        combo.click();
        harness.run_steps(3);
        let choice = harness.get_by_label("切り出さない");
        assert!(harness.ctx.content_rect().contains_rect(choice.rect()));
        choice.click();
        harness.run_steps(3);
        assert_eq!(
            harness.state().settings.favorites[0].cover_auto_crop,
            FavoriteCoverAutoCropPreference::Off
        );
        let db = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().favorites[0].cover_auto_crop,
            FavoriteCoverAutoCropPreference::Off
        );
        assert!(harness.state().view_order_refresh_scan_pending());
        // The editor requested the ordinary reload. Settle that same completion without
        // rendering a grid or consuming thumbnail results in this headless dialog harness.
        harness.state_mut().show_favorites_editor = false;
        let ctx = harness.ctx.clone();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while harness.state().view_order_refresh_scan_pending() {
            harness
                .state_mut()
                .poll_current_view_order_refresh_for_test(&ctx);
            assert!(
                std::time::Instant::now() < deadline,
                "favorite cover reload did not finish"
            );
            std::thread::yield_now();
        }
        // Scan adoption can start the listing's asynchronous page identity/hydration
        // continuation even when sidecar backups are disabled in the App fixture.
        harness
            .state_mut()
            .finish_page_identity_preparation_for_test();
        assert!(!harness.state().sidecar_restore_active());
        assert!(harness.state().items_generation > generation);
        assert_eq!(harness.state().items.len(), 2);
        for thumbnail in &harness.state().thumbnails {
            assert!(
                !matches!(thumbnail, ThumbnailState::Loaded { tex, .. } if tex.id() == previous_texture)
            );
        }
        // Loading installs empty worker queues. Replace only those queues with test-owned
        // queues before the production request producer runs, so no worker can race capture.
        let regular = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
        let heavy = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
        harness.state_mut().reload_queue = Some(regular.clone());
        harness.state_mut().heavy_io_queue = Some(heavy.clone());
        harness
            .state_mut()
            .ensure_navigation_target_thumbnail_requests(&ctx, &[0, 1]);
        let requests: Vec<_> = regular
            .0
            .lock()
            .unwrap()
            .drain(..)
            .chain(heavy.0.lock().unwrap().drain(..))
            .collect();
        assert_eq!(requests.len(), 2);
        for path in [&inside, &outside] {
            let index = harness
                .state()
                .items
                .iter()
                .position(|item| matches!(item, GridItem::Folder(actual) if actual == path))
                .unwrap();
            let request = requests
                .iter()
                .find(|request| request.idx == index)
                .unwrap();
            assert_eq!(request.items_gen, harness.state().items_generation);
            let key = crate::thumb_loader::cache_key_for_request(request).unwrap();
            assert_eq!(key.contains("|autocrop:"), path == &outside);
        }
    }

    #[test]
    fn favorite_cover_auto_crop_follow_global_label_uses_current_global_value() {
        use crate::settings::FavoriteCoverAutoCropPreference::{FollowGlobal, Off, On};
        assert_eq!(
            super::favorite_cover_auto_crop_label(FollowGlobal, true),
            "全体設定に従う（現在: オン）"
        );
        assert_eq!(
            super::favorite_cover_auto_crop_label(FollowGlobal, false),
            "全体設定に従う（現在: オフ）"
        );
        assert_eq!(super::favorite_cover_auto_crop_label(On, false), "切り出す");
        assert_eq!(
            super::favorite_cover_auto_crop_label(Off, true),
            "切り出さない"
        );
    }

    #[test]
    fn full_outcomes_override_display_completion_for_both_indexes() {
        use super::{IndexScanState, metadata_scan_state, name_scan_state};
        use crate::indexer_supervisor::{FullScanOutcome, SupervisorStats};
        use crate::name_index_supervisor::{NameFullScanOutcome, NameIndexStats};
        for (outcome, expected) in [
            (FullScanOutcome::Complete, IndexScanState::Monitoring),
            (FullScanOutcome::Failed, IndexScanState::Failed),
            (FullScanOutcome::Incomplete, IndexScanState::Incomplete),
            (FullScanOutcome::Stopped, IndexScanState::Stopped),
        ] {
            let mut stats = SupervisorStats {
                initial_scan_done: true,
                last_full_outcome: Some(outcome),
                ..SupervisorStats::default()
            };
            assert_eq!(metadata_scan_state(&stats), expected);
            stats.in_full_scan = true;
            assert_eq!(metadata_scan_state(&stats), IndexScanState::Scanning);
        }
        for (outcome, expected) in [
            (NameFullScanOutcome::Complete, IndexScanState::Monitoring),
            (NameFullScanOutcome::Failed, IndexScanState::Failed),
            (NameFullScanOutcome::Cancelled, IndexScanState::Stopped),
        ] {
            let mut stats = NameIndexStats {
                initial_scan_done: true,
                last_full_scan: Some(outcome),
                ..NameIndexStats::default()
            };
            assert_eq!(name_scan_state(&stats), expected);
            stats.in_full_scan = true;
            assert_eq!(name_scan_state(&stats), IndexScanState::Scanning);
        }
        assert_eq!(
            metadata_scan_state(&SupervisorStats {
                initial_scan_done: true,
                initial_scan_skipped: true,
                ..SupervisorStats::default()
            }),
            IndexScanState::Monitoring
        );
        assert_eq!(
            name_scan_state(&NameIndexStats {
                initial_scan_done: true,
                ..NameIndexStats::default()
            }),
            IndexScanState::Monitoring
        );
    }

    #[test]
    fn failed_nested_full_is_visible_in_outer_and_duplicate_favorites() {
        use super::{IndexScanState, metadata_progress_flags};
        let favorites = vec![
            super::ownership_count_tests::progress_favorite(1, "c:/photos"),
            super::ownership_count_tests::progress_favorite(2, "c:/photos/inner"),
            super::ownership_count_tests::progress_favorite(3, "C:/PHOTOS"),
        ];
        let ownership = crate::metadata_ownership::metadata_ownership(&favorites, &[]);
        let stats = std::collections::HashMap::from([
            (
                favorites[0].id,
                crate::indexer_supervisor::SupervisorStats {
                    initial_scan_done: true,
                    ..Default::default()
                },
            ),
            (
                favorites[1].id,
                crate::indexer_supervisor::SupervisorStats {
                    initial_scan_done: true,
                    last_full_outcome: Some(crate::indexer_supervisor::FullScanOutcome::Failed),
                    ..Default::default()
                },
            ),
        ]);
        for favorite in &favorites {
            assert_eq!(
                metadata_progress_flags(&ownership, favorite.id, &stats),
                Some(IndexScanState::Failed)
            );
        }
    }

    #[test]
    fn favorites_full_outcomes_and_maintenance_snapshot_dark() {
        use super::{IndexScanState, draw_fts_maintenance_state, draw_state_inline};
        use crate::fts_integrity::MaintenanceState;
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(760.0, 360.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.heading("お気に入りの Full 結果");
                        for (label, state) in [
                            ("Full 完了 / 起動時確認省略", IndexScanState::Monitoring),
                            ("新しい Full を開始", IndexScanState::Scanning),
                            ("アイテム索引 Full 失敗", IndexScanState::Failed),
                            ("コンテナ索引 Full 失敗", IndexScanState::Failed),
                            ("観測未完了", IndexScanState::Incomplete),
                            ("Full 取消", IndexScanState::Stopped),
                        ] {
                            ui.horizontal(|ui| {
                                ui.label(label);
                                draw_state_inline(ui, true, Some(state), 12345);
                            });
                        }
                        ui.separator();
                        draw_fts_maintenance_state(ui, MaintenanceState::Ready);
                        draw_fts_maintenance_state(ui, MaintenanceState::RebuildOnRestart);
                        draw_fts_maintenance_state(ui, MaintenanceState::RebuildRequestFailed);
                    });
                });
            });
        harness.run();
        harness.snapshot("favorites_full_outcomes_and_maintenance_dark");
    }

    #[test]
    fn favorites_editor_dialog_geometry_stays_inside_small_window() {
        let content_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 360.0));
        let (safe_rect, dialog_size, min_dialog_size) =
            favorites_editor_dialog_geometry(content_rect, true);

        assert_eq!(safe_rect.size(), egui::vec2(608.0, 328.0));
        assert_eq!(dialog_size, safe_rect.size());
        assert_eq!(min_dialog_size, safe_rect.size());
    }

    #[test]
    fn favorites_editor_dialog_geometry_uses_preferred_height_when_it_fits() {
        let content_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 1000.0));
        let (safe_rect, dialog_size, min_dialog_size) =
            favorites_editor_dialog_geometry(content_rect, true);

        assert_eq!(safe_rect.size(), egui::vec2(1248.0, 968.0));
        assert_eq!(dialog_size, egui::vec2(1180.0, 800.0));
        assert_eq!(min_dialog_size, egui::vec2(820.0, 420.0));
    }

    fn report() -> crate::similar_index::IndexReport {
        crate::similar_index::IndexReport {
            discovered: 1_500,
            processed: 1_234,
            ..Default::default()
        }
    }

    fn running(
        stage: crate::similar_index::IndexStage,
        current_path: Option<&str>,
    ) -> crate::similar_index::IndexProgress {
        crate::similar_index::IndexProgress::Running(crate::similar_index::RunningProgress {
            stage,
            current_path: current_path.map(std::path::PathBuf::from),
            report: report(),
        })
    }

    #[test]
    fn favorites_editor_repaint_interval_is_slow_only_when_nothing_progresses() {
        use super::{
            FAVORITES_EDITOR_ACTIVE_REPAINT, FAVORITES_EDITOR_IDLE_REPAINT,
            FavoritesEditorActivity, favorites_editor_repaint_interval,
        };
        use std::time::Duration;

        assert_eq!(FAVORITES_EDITOR_ACTIVE_REPAINT, Duration::from_millis(100));
        assert_eq!(FAVORITES_EDITOR_IDLE_REPAINT, Duration::from_secs(1));
        assert_eq!(
            favorites_editor_repaint_interval(FavoritesEditorActivity::default()),
            FAVORITES_EDITOR_IDLE_REPAINT,
            "何も動いていなければ 1 秒まで落とす"
        );

        // 単独の理由 3 つと、その全組み合わせ。1 つでも立っていれば 100ms。
        for indexer_progress_visible in [false, true] {
            for similar_index_running in [false, true] {
                for similar_summary_loading in [false, true] {
                    let activity = FavoritesEditorActivity {
                        indexer_progress_visible,
                        similar_index_running,
                        similar_summary_loading,
                    };
                    let expected = if indexer_progress_visible
                        || similar_index_running
                        || similar_summary_loading
                    {
                        FAVORITES_EDITOR_ACTIVE_REPAINT
                    } else {
                        FAVORITES_EDITOR_IDLE_REPAINT
                    };
                    assert_eq!(
                        favorites_editor_repaint_interval(activity),
                        expected,
                        "{activity:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn similar_index_running_excludes_terminal_states() {
        use super::similar_index_is_running;
        use crate::similar_index::{IndexDegradedReason, IndexProgress, IndexStage};

        for progress in [
            running(IndexStage::Opening, None),
            running(IndexStage::Scanning, Some("book.jpg")),
            running(IndexStage::Pruning, None),
            IndexProgress::AwaitingArray(report()),
            IndexProgress::AwaitingWatch(report()),
        ] {
            assert!(similar_index_is_running(&progress), "{progress:?}");
        }

        // 終端状態。`Degraded` / `Failed` は活動行を出し続けるが文言は変わらない。
        for progress in [
            IndexProgress::Idle,
            IndexProgress::Complete(report()),
            IndexProgress::Cancelled(report()),
            IndexProgress::Degraded {
                report: report(),
                reason: IndexDegradedReason::WatchUnavailable,
            },
            IndexProgress::Failed("DBを開けません".to_owned()),
        ] {
            assert!(!similar_index_is_running(&progress), "{progress:?}");
        }
    }

    #[test]
    fn similar_index_progress_presentation_covers_every_variant_stage_and_reason() {
        use crate::similar_index::{IndexDegradedReason, IndexProgress, IndexStage};
        use SimilarIndexProgressTone::{Complete, Error, Pending};

        let cases = vec![
            (
                IndexProgress::Idle,
                SimilarIndexProgressPresentation {
                    inline_label: "⏳ 起動中",
                    inline_tone: Pending,
                    activity: None,
                },
            ),
            (
                running(IndexStage::Opening, None),
                SimilarIndexProgressPresentation {
                    inline_label: "⏳ 作成中",
                    inline_tone: Pending,
                    activity: Some("準備中".to_owned()),
                },
            ),
            (
                running(IndexStage::Scanning, Some("book.jpg")),
                SimilarIndexProgressPresentation {
                    inline_label: "⏳ 作成中",
                    inline_tone: Pending,
                    activity: Some(
                        "画像を確認中  確認済み 1,234 件（発見済み 1,500 件・総数未確定）  book.jpg"
                            .to_owned(),
                    ),
                },
            ),
            (
                running(IndexStage::Pruning, None),
                SimilarIndexProgressPresentation {
                    inline_label: "⏳ 作成中",
                    inline_tone: Pending,
                    activity: Some(
                        "更新内容を整理中  確認済み 1,234 件（発見済み 1,500 件）".to_owned(),
                    ),
                },
            ),
            (
                IndexProgress::AwaitingWatch(report()),
                SimilarIndexProgressPresentation {
                    inline_label: "⏳ 監視準備中",
                    inline_tone: Pending,
                    activity: Some("フォルダー監視の準備待ち".to_owned()),
                },
            ),
            (
                IndexProgress::AwaitingArray(report()),
                SimilarIndexProgressPresentation {
                    inline_label: "⏳ 作成中",
                    inline_tone: Pending,
                    activity: Some("検索用一覧へ反映中".to_owned()),
                },
            ),
            (
                IndexProgress::Complete(report()),
                SimilarIndexProgressPresentation {
                    inline_label: "✅ 監視中",
                    inline_tone: Complete,
                    activity: None,
                },
            ),
            (
                IndexProgress::Cancelled(report()),
                SimilarIndexProgressPresentation {
                    inline_label: "⚠ 中断",
                    inline_tone: Pending,
                    activity: None,
                },
            ),
            (
                IndexProgress::Degraded {
                    report: report(),
                    reason: IndexDegradedReason::FilesystemObservationIncomplete,
                },
                SimilarIndexProgressPresentation {
                    inline_label: "⚠ 更新未完了",
                    inline_tone: Error,
                    activity: Some(
                        "更新未完了: ファイルの確認が完了しませんでした。既存の索引は保持されています"
                            .to_owned(),
                    ),
                },
            ),
            (
                IndexProgress::Degraded {
                    report: report(),
                    reason: IndexDegradedReason::ArrayPublication("接続が切れました".to_owned()),
                },
                SimilarIndexProgressPresentation {
                    inline_label: "⚠ 更新未完了",
                    inline_tone: Error,
                    activity: Some(
                        "更新未完了: 検索用一覧への反映を確認できませんでした: 接続が切れました"
                            .to_owned(),
                    ),
                },
            ),
            (
                IndexProgress::Degraded {
                    report: report(),
                    reason: IndexDegradedReason::WatchUnavailable,
                },
                SimilarIndexProgressPresentation {
                    inline_label: "⚠ 更新未完了",
                    inline_tone: Error,
                    activity: Some(
                        "更新未完了: 一部フォルダーの監視を確認できません。索引は作成済みです"
                            .to_owned(),
                    ),
                },
            ),
            (
                IndexProgress::Failed("DBを開けません".to_owned()),
                SimilarIndexProgressPresentation {
                    inline_label: "⚠ 作成失敗",
                    inline_tone: Error,
                    activity: Some("失敗: DBを開けません".to_owned()),
                },
            ),
        ];

        for (progress, expected) in cases {
            assert_eq!(
                similar_index_progress_presentation(true, &progress),
                expected
            );
        }
    }

    #[test]
    fn similar_index_progress_presentation_disables_only_the_inline_status() {
        let progress = running(crate::similar_index::IndexStage::Scanning, None);
        let presentation = similar_index_progress_presentation(false, &progress);

        assert_eq!(presentation.inline_label, "—");
        assert_eq!(presentation.inline_tone, SimilarIndexProgressTone::Weak);
        assert_eq!(
            presentation.activity.as_deref(),
            Some("画像を確認中  確認済み 1,234 件（発見済み 1,500 件・総数未確定）")
        );
    }

    #[test]
    fn similar_index_progress_snapshot_dark() {
        use crate::similar_index::{IndexDegradedReason, IndexProgress, IndexStage};

        let fixtures = vec![
            ("無効", false, IndexProgress::Complete(report())),
            ("確認中", true, running(IndexStage::Scanning, None)),
            ("整理中", true, running(IndexStage::Pruning, None)),
            ("監視待ち", true, IndexProgress::AwaitingWatch(report())),
            ("一覧反映", true, IndexProgress::AwaitingArray(report())),
            (
                "確認失敗",
                true,
                IndexProgress::Degraded {
                    report: report(),
                    reason: IndexDegradedReason::FilesystemObservationIncomplete,
                },
            ),
            (
                "反映失敗",
                true,
                IndexProgress::Degraded {
                    report: report(),
                    reason: IndexDegradedReason::ArrayPublication("接続が切れました".to_owned()),
                },
            ),
            (
                "監視不能",
                true,
                IndexProgress::Degraded {
                    report: report(),
                    reason: IndexDegradedReason::WatchUnavailable,
                },
            ),
        ];
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(900.0, 270.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(egui::RichText::new("別バージョン索引の進行状態").strong());
                        ui.separator();
                        egui::Grid::new("similar_index_progress_snapshot")
                            .num_columns(3)
                            .spacing(egui::vec2(10.0, 5.0))
                            .striped(true)
                            .show(ui, |ui| {
                                for (fixture_label, enabled, progress) in &fixtures {
                                    ui.label(egui::RichText::new(*fixture_label).size(11.0));
                                    draw_similar_state_inline(ui, *enabled, progress);
                                    if let Some(activity) =
                                        similar_index_progress_presentation(*enabled, progress)
                                            .activity
                                    {
                                        draw_background_indexer_activity_row(
                                            ui,
                                            "別バージョン",
                                            &activity,
                                        );
                                    } else {
                                        ui.label("");
                                    }
                                    ui.end_row();
                                }
                            });
                    });
                });
            });
        harness.run();
        harness.snapshot("favorites_similar_index_progress_dark");
    }
}
