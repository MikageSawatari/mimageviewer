//! Ctrl+G グローバルメタ検索の UI + 状態管理 (docs/archive/search-metadata/search-expansion-design.md §10.3)。
//!
//! - 状態: `GlobalSearchState` (App が所有)
//! - キーバインド: Ctrl+G で開く / 入力欄へ移る
//! - トップパネル: クエリ入力 + 進捗バッジ
//! - streaming 受信: `poll_events()` が SearchStreamEvent を try_recv で消費、
//!   ContainerHit に集約、items を再構築
//!
//! ## v1 スコープ
//!
//! - トップレベル集約ビュー (ヒットを含むフォルダ/ZIP を SearchContainer セルで並べる)
//! - Drill-down view (1 階層降りた先の絞り込み表示) は本モジュールには含まず、
//!   後続コミットで追加予定 (docs §10.3 の [3] 絞り込みビュー)

use crate::app::listing_sort::{without_lazy_metric_order, without_lazy_metric_request};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use eframe::egui;

use uuid::Uuid;

use crate::app::{App, is_thumb_adjust_target};
use crate::fts_index::{IndexKind, SearchTarget, SourceKind};
use crate::global_search::{DoneReason, GlobalHit, SearchStreamEvent};
use crate::grid_item::{ContainerRepresentative, GridItem, SearchContainerKind, ThumbnailState};
use crate::indexer_manager::SearchHandle;

mod everything;
#[cfg(test)]
mod thumbnail_owner_tests;
#[cfg(test)]
pub(crate) use everything::tests::{
    adopt as adopt_everything_for_test,
    assert_return_only as assert_everything_return_only_for_test,
    dataset as everything_dataset_for_test, start_fake_run as start_everything_for_test,
};
use everything::{SearchMetadataInstall, SearchMetadataResources};

impl SearchMetadataResources {
    fn for_app(app: &App) -> Self {
        let identity = app.thumbnail_pool_identity();
        let thumbnail_owner = if matches!(
            &app.thumbnail_pool_catalog,
            crate::app::ThumbnailPoolCatalog::View(path)
                if *path == crate::app::search_results_synthetic_path()
        ) && let Some(identity) = identity.as_ref()
        {
            SearchThumbnailOwner::Current {
                identity: Arc::clone(identity),
                resources: everything::metadata::FolderThumbnailResources {
                    cache: Arc::clone(
                        app.current_color_cache_map
                            .as_ref()
                            .expect("installed search pool owns its thumbnail memory"),
                    ),
                    catalog: app.current_color_catalog.clone(),
                    catalog_work: crate::catalog::CatalogWork::default(),
                    sort: app.settings.folder_thumb_sort,
                    depth: app.settings.folder_thumb_depth,
                    layout: app.settings.folder_thumb_layout,
                },
            }
        } else {
            SearchThumbnailOwner::Prepare {
                request: SearchThumbnailInitRequest {
                    catalog_work: crate::catalog::CatalogWork::default(),
                    sort: app.settings.folder_thumb_sort,
                    depth: app.settings.folder_thumb_depth,
                    layout: app.settings.folder_thumb_layout,
                },
                replaced: identity,
            }
        };
        Self {
            thumbnail_owner,
            archive_cache_db: app.archive_cache_db.clone(),
            pin_db: app.folder_thumb_pin_db.clone(),
            tags_db_path: app.tags_db.as_ref().map(|db| db.read_path().to_path_buf()),
            video_pins: app.video_pin_db.as_ref().and_then(|db| db.read_source()),
        }
    }
}

/// Captures either the search pool, or the owner that a new search pool replaces.
/// Prepare deliberately contains no resources belonging to the outgoing list.
#[derive(Clone)]
pub(crate) enum SearchThumbnailOwner {
    Current {
        identity: Arc<AtomicBool>,
        resources: everything::metadata::FolderThumbnailResources,
    },
    Prepare {
        request: SearchThumbnailInitRequest,
        replaced: Option<Arc<AtomicBool>>,
    },
}

impl Default for SearchThumbnailOwner {
    fn default() -> Self {
        Self::Prepare {
            request: SearchThumbnailInitRequest {
                catalog_work: crate::catalog::CatalogWork::default(),
                sort: Default::default(),
                depth: 0,
                layout: Default::default(),
            },
            replaced: None,
        }
    }
}

impl SearchThumbnailOwner {
    fn is_current(&self, current: &Self) -> bool {
        match (self, current) {
            (
                Self::Current {
                    identity,
                    resources,
                },
                Self::Current {
                    identity: now,
                    resources: now_resources,
                },
            ) => {
                Arc::ptr_eq(identity, now)
                    && resources.identity() == now_resources.identity()
                    && resources.catalog_work.identity() == now_resources.catalog_work.identity()
            }
            (
                Self::Prepare { request, replaced },
                Self::Prepare {
                    request: now_request,
                    replaced: now,
                },
            ) => {
                let same_owner = match (replaced, now) {
                    (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                    (None, None) => true,
                    _ => false,
                };
                same_owner
                    && request.sort == now_request.sort
                    && request.depth == now_request.depth
                    && request.layout == now_request.layout
                    && request.catalog_work.identity() == now_request.catalog_work.identity()
            }
            _ => false,
        }
    }

    fn folder_resources(&self) -> Option<&everything::metadata::FolderThumbnailResources> {
        match self {
            Self::Current { resources, .. } => Some(resources),
            Self::Prepare { .. } => None,
        }
    }

    fn prepare(&self) -> Option<PreparedSearchThumbnails> {
        match self {
            Self::Current { .. } => None,
            Self::Prepare { request, .. } => Some(request.prepare()),
        }
    }

    fn prepared_folder_resources(
        &self,
        prepared: Option<&PreparedSearchThumbnails>,
    ) -> Option<everything::metadata::FolderThumbnailResources> {
        match self {
            Self::Current { .. } => self.folder_resources().cloned(),
            Self::Prepare { request, .. } => Some(prepared?.folder_resources(
                request.sort,
                request.depth,
                request.layout,
                request.catalog_work.clone(),
            )),
        }
    }
}

#[derive(Clone)]
pub(crate) struct SearchThumbnailInitRequest {
    catalog_work: crate::catalog::CatalogWork,
    sort: crate::settings::SortOrder,
    depth: u32,
    layout: crate::settings::FolderThumbLayout,
}

struct PreparedSearchThumbnails {
    cache: Arc<std::sync::RwLock<HashMap<String, crate::catalog::CacheEntry>>>,
    catalog: Option<Arc<crate::catalog::CatalogDb>>,
}

impl SearchThumbnailInitRequest {
    fn prepare(&self) -> PreparedSearchThumbnails {
        // Use the same admitted catalog open / load as other aggregate preparations.
        // A failed cache open still permits ordinary in-memory thumbnail generation.
        let catalog = match self
            .catalog_work
            .open(&crate::app::search_results_synthetic_path())
        {
            Ok(db) => Some(Arc::new(db)),
            Err(error) => {
                let access = self.catalog_work.access();
                if access.is_admitted(self.catalog_work.identity().1) {
                    access.record_cache_error(format!("search thumbnail catalog open: {error}"));
                }
                crate::logger::log(format!(
                    "search: catalog open failed in prepare worker: {error}"
                ));
                None
            }
        };
        let entries = catalog
            .as_ref()
            .and_then(|db| {
                db.load_all()
                    .map_err(|error| {
                        db.record_cache_error(format!("search thumbnail catalog load: {error}"));
                        crate::logger::log(format!(
                            "search: catalog load failed in prepare worker: {error}"
                        ));
                    })
                    .ok()
            })
            .unwrap_or_default();
        PreparedSearchThumbnails {
            cache: Arc::new(std::sync::RwLock::new(entries)),
            catalog,
        }
    }
}

impl PreparedSearchThumbnails {
    fn folder_resources(
        &self,
        sort: crate::settings::SortOrder,
        depth: u32,
        layout: crate::settings::FolderThumbLayout,
        catalog_work: crate::catalog::CatalogWork,
    ) -> everything::metadata::FolderThumbnailResources {
        everything::metadata::FolderThumbnailResources {
            cache: Arc::clone(&self.cache),
            catalog: self.catalog.clone(),
            catalog_work,
            sort,
            depth,
            layout,
        }
    }
}
pub(crate) use everything::{EverythingChildAdmission, SearchOpenOrigin};
pub(crate) use everything::{
    EverythingPosition, EverythingReturn, MetadataAppliedSpec, SearchAccepted, SearchProducer,
    SearchProjection, SearchSource,
};
pub(crate) use everything::{EverythingSearchEntryAvailability, everything_search_menu_button};
pub use everything::{
    draw_everything_progress_snapshot_fixture,
    draw_everything_search_disabled_menu_snapshot_fixture, draw_everything_search_snapshot_fixture,
};

// -----------------------------------------------------------------------
// 検索フィルタ (§19.7 ドロップダウン対応)
// -----------------------------------------------------------------------

/// Ctrl+G の 3 ドロップダウン (お気に入り / タイプ / 検索対象) を保持する (§19.2)。
/// 変更時は `reset_for_new_query` と同じ経路で検索を再実行する。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalSearchFilters {
    /// None = 登録済み全お気に入りを対象。Some(id) なら当 favorite 配下に限定。
    pub favorite: Option<Uuid>,
    /// None = 全タイプ (画像/PDF/動画/音声)。Some(k) で単一種別に限定。
    pub kind: Option<IndexKind>,
    /// 検索対象ソース。既定は All (= 全ソース OR)。
    pub target: SearchTarget,
    /// OR 検索モード (docs §20)。true で include トークンを OR 結合 (NOT は AND のまま)。
    pub or_mode: bool,
}

impl Default for GlobalSearchFilters {
    fn default() -> Self {
        Self {
            favorite: None,
            kind: None,
            target: SearchTarget::All,
            or_mode: false,
        }
    }
}

fn resolve_favorite_filter(
    selected: &mut Option<Uuid>,
    favorites: &[crate::settings::FavoriteEntry],
    ownership: &crate::metadata_ownership::MetadataOwnership,
) -> Vec<Uuid> {
    // 選択できるかは保存フラグで判定する。同 root の非所有者も ON なら選択を保つ。
    if selected.is_some_and(|id| {
        !favorites
            .iter()
            .any(|favorite| favorite.id == id && favorite.auto_index_metadata)
    }) {
        *selected = None;
    }
    match *selected {
        Some(id) => ownership.filter_set(id),
        None => ownership.effective_ids(),
    }
}

/// ドロップダウン表示用ラベル (UI のみで使う)。
pub fn kind_label(k: IndexKind) -> &'static str {
    match k {
        IndexKind::Folder => "フォルダ",
        IndexKind::Image => "画像",
        IndexKind::Zip => "書庫・フォルダの本",
        IndexKind::Pdf => "PDF / EPUB ファイル",
        IndexKind::Video => "動画ファイル",
        IndexKind::Audio => "音声ファイル",
    }
}

/// 「検索対象」ドロップダウンに出すソース選択肢 (単一 source / All)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetChoice {
    All,
    Only(SourceKind),
}

impl TargetChoice {
    pub fn label(self) -> &'static str {
        match self {
            TargetChoice::All => "すべての対象",
            TargetChoice::Only(SourceKind::Filename) => "ファイル名",
            TargetChoice::Only(SourceKind::Exif) => "EXIF",
            TargetChoice::Only(SourceKind::XmpTweet) => "XMP ツイート情報",
            TargetChoice::Only(SourceKind::PngPrompt) => "AI プロンプト (PNG)",
            TargetChoice::Only(SourceKind::PdfMeta) => "PDF メタ情報",
            TargetChoice::Only(SourceKind::VideoMeta) => "動画メタ情報",
            TargetChoice::Only(SourceKind::Tags) => "タグ",
            TargetChoice::Only(SourceKind::Sidecar) => "サイドカー",
            TargetChoice::Only(SourceKind::AiCaption) => "AI 説明",
            TargetChoice::Only(SourceKind::Transcript) => "文字起こし",
        }
    }

    pub fn to_target(self) -> SearchTarget {
        match self {
            TargetChoice::All => SearchTarget::All,
            TargetChoice::Only(s) => SearchTarget::Only(vec![s]),
        }
    }

    pub fn from_target(t: &SearchTarget) -> Self {
        match t {
            SearchTarget::All => TargetChoice::All,
            SearchTarget::Only(v) if v.len() == 1 && v[0] == SourceKind::Tags => TargetChoice::All,
            SearchTarget::Only(v) if v.len() == 1 => TargetChoice::Only(v[0]),
            // 複数選択は v1 UI ではサポートしない (内部表現としては可能)。All にフォールバック。
            SearchTarget::Only(_) => TargetChoice::All,
        }
    }
}

/// ドロップダウン列挙用。順序はラベル辞書ではなく UI 上の表示順 (ユーザーがよく使う順)。
pub const TARGET_CHOICES: &[TargetChoice] = &[
    TargetChoice::All,
    TargetChoice::Only(SourceKind::Filename),
    TargetChoice::Only(SourceKind::Exif),
    TargetChoice::Only(SourceKind::XmpTweet),
    TargetChoice::Only(SourceKind::PngPrompt),
    TargetChoice::Only(SourceKind::PdfMeta),
    TargetChoice::Only(SourceKind::VideoMeta),
    TargetChoice::Only(SourceKind::Sidecar),
    TargetChoice::Only(SourceKind::AiCaption),
    TargetChoice::Only(SourceKind::Transcript),
];

/// 実際の対象選択widgetをheadlessのhandler/PNG検査でも使う。
fn draw_target_combo(ui: &mut egui::Ui, choice: &mut TargetChoice, height: f32) {
    let combo = egui::ComboBox::from_id_salt("global_search_target")
        .selected_text(choice.label())
        .width(160.0)
        .height(height)
        .show_ui(ui, |ui| {
            for &next in TARGET_CHOICES {
                ui.selectable_value(choice, next, next.label());
            }
        });
    crate::ui_helpers::set_accessibility_label(&combo.response, "検索対象");
}

// Zip represents captioned archive/folder books together (local-vlm-caption-plan §21.15.3).
pub const KIND_CHOICES: &[Option<IndexKind>] = &[
    None,
    Some(IndexKind::Image),
    Some(IndexKind::Pdf),
    Some(IndexKind::Video),
    Some(IndexKind::Audio),
    Some(IndexKind::Zip),
];

fn search_scope_kinds(kind: Option<IndexKind>) -> Option<Vec<IndexKind>> {
    kind.map(|kind| match kind {
        IndexKind::Zip => vec![IndexKind::Zip, IndexKind::Folder],
        other => vec![other],
    })
}

/// 1 フレームで消費するイベント数の上限 (UI ブロックを防ぐ)。
const MAX_EVENTS_PER_FRAME: usize = 8;
/// ContainerHit の再ソート間隔 (チラつき防止、docs §10.4.3)。
const RESORT_INTERVAL_MS: u64 = 1000;
/// Ctrl+G 一覧ビューが自動で集約ビューへ切り替わる総ヒット数の閾値
/// (docs/search-container-item-redesign.md §4.3.2)。
const AGGREGATE_AUTO_THRESHOLD: usize = 1000;
const GLOBAL_SEARCH_STATUS_TEXT_SIZE: f32 = 11.0;
const GLOBAL_SEARCH_STATUS_MIN_WIDTH: f32 = 48.0;
const GLOBAL_SEARCH_STATUS_MAX_WIDTH: f32 = 260.0;
const GLOBAL_SEARCH_STATUS_PADDING_X: f32 = 4.0;
const GLOBAL_SEARCH_TAG_BRIDGE_LIMIT: usize = 3;

fn global_search_status_width(ui: &egui::Ui, text: &str, color: egui::Color32) -> (f32, bool) {
    let galley = ui.painter().layout_no_wrap(
        text.to_owned(),
        egui::FontId::proportional(GLOBAL_SEARCH_STATUS_TEXT_SIZE),
        color,
    );
    let needed = (galley.size().x + GLOBAL_SEARCH_STATUS_PADDING_X).ceil();
    let max_width = ui
        .available_width()
        .max(GLOBAL_SEARCH_STATUS_MIN_WIDTH)
        .min(GLOBAL_SEARCH_STATUS_MAX_WIDTH);
    let width = needed.clamp(GLOBAL_SEARCH_STATUS_MIN_WIDTH, max_width);
    let truncated = needed > width + 0.5;
    (width, truncated)
}

fn draw_global_search_status(
    ui: &mut egui::Ui,
    text: String,
    color: egui::Color32,
    hover: Option<String>,
) {
    let (status_width, truncated) = global_search_status_width(ui, &text, color);
    let hover_text = hover.or_else(|| truncated.then(|| text.clone()));
    let response = ui.add_sized(
        [status_width, ui.spacing().interact_size.y],
        egui::Label::new(
            egui::RichText::new(text)
                .size(GLOBAL_SEARCH_STATUS_TEXT_SIZE)
                .color(color),
        )
        .truncate(),
    );
    if let Some(hover) = hover_text {
        response.on_hover_text(hover);
    }
}

/// 純粋な拒否バッジ描画。製品と同じ幅制限・全文 hover を snapshot で確認する。
pub fn draw_global_search_reject_snapshot_fixture(ui: &mut egui::Ui, terms: &[&str]) {
    let message = crate::global_search::RejectReason::TooShort(
        terms.iter().map(|term| (*term).into()).collect(),
    )
    .as_user_message();
    draw_global_search_status(ui, message, egui::Color32::from_rgb(200, 120, 40), None);
}

/// Ctrl+G の drill-down 状態。コンテナにドリルインしているときだけ `Some` で保持される
/// (docs/search-container-item-redesign.md §4.3.2)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrillState {
    /// ドリルインの起点 (SearchContainer のパス)
    pub container_root: PathBuf,
    /// 現在地 (container_root と同じか、その配下の子フォルダ)
    pub current_path: PathBuf,
    /// container が ZIP ファイルか
    pub is_zip: bool,
}

/// Ctrl+G の実効ビュー (docs/search-container-item-redesign.md §4.3.1)。
///
/// このenum は状態として保持しない。`GlobalSearchState` の `aggregate` / `drill` から
/// [`GlobalSearchState::view`] で導出される。`drill` を None にするだけで `aggregate`
/// に応じて一覧 / 集約へ正しく戻れる、という導出モデルにすることでドリルバックの
/// 戻り先を別途覚える必要をなくしている。
///
/// DrilledInto 時は「現在地 (current_path) 直下に落ちるヒット + ヒットを含む子フォルダ」
/// だけを表示する (ヒットが 1 件もない枝は枝刈り)。Ctrl+↑↓ はこの枝刈り済みツリー
/// 上で移動する。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GlobalSearchView {
    /// 一覧 (Flat): 全ヒットを個々のサムネイルで平置きする。
    Flat,
    /// 集約 (Aggregated): SearchContainer セルがヒット件数降順で並ぶ。
    Aggregated,
    /// drill-down 中。
    /// - `container_root`: ドリルインの起点 (SearchContainer のパス)
    /// - `current_path`: 現在地 (container_root と同じか、その配下の子フォルダ)
    /// - `is_zip`: container が ZIP ファイルか
    DrilledInto {
        container_root: PathBuf,
        current_path: PathBuf,
        is_zip: bool,
    },
}

#[derive(Clone)]
struct SearchViewWish {
    source: SearchProjection,
    adoption: SearchViewAdoption,
    sequence: u64,
    run_sequence: u64,
    query: String,
    filters: GlobalSearchFilters,
    visibility: crate::file_type_visibility::FileTypeVisibility,
    source_generation: u64,
    context: crate::app::ViewerContextId,
    through_batch: u64,
    view: GlobalSearchView,
    sort_mode: ContainerSortMode,
    order_request: crate::rating_sort::ListingOrderRequest,
    rating_write_generation: u64,
    rating_preview: crate::rating_membership::RatingPreviewRecipe,
    rating_adoption: crate::rating_membership::RatingAdoptionIntent,
    rating_filter: [bool; 6],
    done: bool,
    survivor_order: Option<Vec<String>>,
}

/// A prepared Search projection either adopts a main route or reprojects a mounted
/// read-only context. It never infers navigation from painting or item generations.
#[derive(Clone)]
enum SearchViewAdoption {
    Main {
        navigation: crate::app::MainListNavigation,
        destination: crate::app::FolderNavHistoryEntry,
    },
    Reprojection,
}

#[derive(Clone, Copy)]
enum SearchItemsRebuild {
    Ordinary,
    /// The accepted Ready owner finishes its paired viewer transfer before
    /// rebuilding visibility and deciding membership in the new index space.
    DeferredRatingMembership,
}

enum SearchPrepareCommand {
    MetadataResources(SearchMetadataResources),
    Everything(String, crate::everything_ipc::CancelHandle),
    Batch(u64, Vec<GlobalHit>),
    Mtime(MtimeLookupResult),
    View(SearchViewWish),
    RatingWrites {
        updates: Vec<(String, u8)>,
        through_generation: u64,
    },
}

enum SearchPrepareOutput {
    EverythingData(Arc<crate::everything_results::EverythingDataset>),
    EverythingFailed(String),
    RatedBatch(u64, Vec<GlobalHit>, SearchRatingProvenance),
    Ready(SearchViewWish, SearchPreparedItems),
    Retry(SearchViewWish),
    Failed(SearchViewWish, String),
}

struct SearchPreparedItems {
    thumbnail_owner: SearchThumbnailOwner,
    thumbnail_init: Option<PreparedSearchThumbnails>,
    metadata: SearchMetadataInstall,
    rating_provenance: SearchRatingProvenance,
    page_identity_index: Arc<crate::app::file_type_resume::PreparedPageIdentityIndex>,
    items: Vec<GridItem>,
    image_metas: Vec<Option<(i64, i64)>>,
    video_thumb_overrides: HashMap<String, std::path::PathBuf>,
    drilled_counts: HashMap<String, [u32; 6]>,
    drill_branches: HashSet<PathBuf>,
    page_edits: crate::app::page_edit_snapshot::StablePageEditProjection,
    ratings: Option<(HashMap<usize, u8>, u64)>,
    hit_rating_values: Option<HashMap<String, u8>>,
    rating_sort_failed: bool,
    #[cfg(test)]
    lookup_passes: usize,
    #[cfg(test)]
    looked_up_keys: usize,
}

/// Explicit install input: Everything must supply the completed worker payload,
/// including an empty map. Existing Ctrl+G keeps its separately tracked DB path.
enum SearchVideoPins {
    Existing,
    Prepared(Arc<HashMap<PathBuf, Vec<u8>>>),
}

/// Facts actually read by the worker, rather than the epoch at request creation.
#[derive(Clone, Copy)]
struct SearchRatingProvenance {
    stamp: crate::page_edit_write_epoch::WriteStamp,
    session_generation: u64,
}

impl SearchRatingProvenance {
    fn accepts(self, generation: u64) -> bool {
        self.session_generation == generation && crate::rating_db::RATING_WRITES.accepts(self.stamp)
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Default)]
pub(crate) struct SearchPrepareTestMetrics {
    pub(crate) rated_batches: u64,
    pub(crate) lookup_passes: usize,
    pub(crate) looked_up_keys: usize,
    pub(crate) stale_rejections: usize,
    pub(crate) ui_accept_ms: f64,
}

pub(crate) struct SearchPageEditPrepare {
    tx: mpsc::Sender<SearchPrepareCommand>,
    rx: mpsc::Receiver<SearchPrepareOutput>,
    cancel: Arc<AtomicBool>,
    next_sequence: u64,
    raw_batch_sequence: u64,
    rated_batch_sequence: u64,
    in_flight: Option<u64>,
    desired: Option<SearchViewWish>,
    #[cfg(test)]
    hold_ready_for_test: bool,
    #[cfg(test)]
    held_ready_for_test: Option<SearchPrepareOutput>,
    #[cfg(test)]
    metrics: SearchPrepareTestMetrics,
}

impl Drop for SearchPageEditPrepare {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl SearchPageEditPrepare {
    fn spawn(
        ctx: &egui::Context,
        available: crate::app::page_edit_snapshot::PageEditAvailability,
        visibility: crate::file_type_visibility::FileTypeVisibility,
        settings: crate::settings::Settings,
        resources: SearchMetadataResources,
    ) -> Result<Self, String> {
        let (tx, command_rx) = mpsc::channel();
        let (output_tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let repaint = ctx.clone();
        #[cfg(test)]
        let test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::capture();
        std::thread::Builder::new()
            .name("search-page-edit-prepare".into())
            .spawn(move || {
                #[cfg(test)]
                let _test_epoch_scope =
                    test_epoch_scope.map(crate::page_edit_write_epoch::TestEpochScope::enter);
                search_prepare_worker(
                    command_rx,
                    output_tx,
                    worker_cancel,
                    repaint,
                    available,
                    visibility,
                    settings,
                    resources,
                );
            })
            .map_err(|error| format!("検索結果の準備 worker を起動できません: {error}"))?;
        Ok(Self {
            tx,
            rx,
            cancel,
            next_sequence: 0,
            raw_batch_sequence: 0,
            rated_batch_sequence: 0,
            in_flight: None,
            desired: None,
            #[cfg(test)]
            hold_ready_for_test: false,
            #[cfg(test)]
            held_ready_for_test: None,
            #[cfg(test)]
            metrics: SearchPrepareTestMetrics::default(),
        })
    }

    fn send_next(&mut self) {
        if self.in_flight.is_some() {
            return;
        }
        if let Some(wish) = self.desired.clone() {
            if self
                .tx
                .send(SearchPrepareCommand::View(wish.clone()))
                .is_ok()
            {
                self.in_flight = Some(wish.sequence);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagBridgeSuggestion {
    pub tag: String,
    pub tag_key: String,
    pub count: usize,
}

/// Shared Ctrl+G / Ctrl+F tag-view bridge; drawing needs no App or database.
pub(crate) fn draw_tag_bridge_suggestions(
    ui: &mut egui::Ui,
    suggestions: &[TagBridgeSuggestion],
    indent: f32,
    hover: &str,
) -> Option<String> {
    crate::ui_helpers::indented_wrapped(ui, indent, |ui| {
        ui.label(
            egui::RichText::new("タグ候補:")
                .size(11.0)
                .color(ui.visuals().weak_text_color()),
        )
        .on_hover_text(hover);
        let mut clicked = None;
        for suggestion in suggestions {
            let label = format!("#{} ({}件)", suggestion.tag, suggestion.count);
            if ui
                .small_button(label)
                .on_hover_text("タグビューで表示")
                .clicked()
            {
                clicked = Some(suggestion.tag.clone());
            }
        }
        clicked
    })
    .inner
}

/// Ctrl+G 検索の状態 (App が所有する)。
pub struct GlobalSearchState {
    pub(crate) source: SearchSource,
    pub(crate) accepted: SearchAccepted,
    /// true のとき、トップバー表示 + 検索結果ビュー有効
    pub active: bool,
    /// クエリ入力テキスト
    pub metadata_draft: String,
    pub everything_draft: String,
    /// 最後に実行したクエリ (変更検知用)
    pub last_executed: String,
    /// Accepted metadata request; drafts never identify streamed or retained hits.
    pub(crate) metadata_run: MetadataAppliedSpec,
    /// Changes on every new search intent, including the debounce interval.
    pub run_sequence: u64,
    /// Immutable policy of the run that produced the retained hits and aggregates.
    pub visibility: crate::file_type_visibility::FileTypeVisibility,
    /// 次フレームでフォーカス要求
    pub focus_request: bool,
    /// TextEdit がフォーカスを持っているか (他キーバインドが取らないようにするため)
    pub has_focus: bool,
    /// Shared by the temporary bar and the pinned input.
    pub input_quiet: Option<crate::search_input_quiet::SearchInputQuietReservation>,
    /// 最後に結果をソートし直した時刻
    pub last_sort_at: Option<Instant>,
    /// 起動中の検索
    pub(crate) pending: Option<SearchProducer>,
    /// One prepare owner per Ctrl+G run. Hit batches use a FIFO; view wishes coalesce.
    pub(crate) page_edit_prepare: Option<SearchPageEditPrepare>,
    /// Normalized parent-container key → hit with original display/open path.
    pub containers: HashMap<PathBuf, ContainerHit>,
    /// 生の全ヒット (drill-down 時に container でフィルタするため保持)
    pub all_hits: Vec<GlobalHit>,
    /// Branches of the accepted projection, distinct from direct folder-book hits.
    drill_branches: HashSet<PathBuf>,
    /// 集約トグルの状態 (false = 一覧, true = 集約)。`drill` が Some のときは
    /// ドリルインビューが優先されるので、この値は「ドリルバック先」を決める。
    pub aggregate: bool,
    /// `aggregate` がまだ自動制御下か (true) / ユーザーが固定したか (false)。
    /// ストリーミング中にヒット数が閾値を超えると自動で集約へ切り替わるが、
    /// ユーザーがトグル操作・結果操作・ドリルインをした時点で false に倒れる
    /// (docs/search-container-item-redesign.md §4.3.2)。
    pub aggregate_auto: bool,
    /// drill-down 状態。コンテナにドリルインしていれば Some。
    pub drill: Option<DrillState>,
    /// streaming 経過統計
    pub total_valid: usize,
    pub total_scanned: usize,
    /// 完了フラグ
    pub done: bool,
    /// HARD_MAX で打ち切られたか
    pub truncated: bool,
    /// RejectReason のユーザー向けメッセージ (空クエリ / 短すぎる / NOT-only)
    pub reject_message: Option<String>,
    /// Ctrl+G クエリと一致する mIV タグ。FTS には混ぜず、タグビューへの誘導だけに使う。
    pub tag_bridge_suggestions: Vec<TagBridgeSuggestion>,
    /// Ctrl+G 以前の current_folder (戻り先として保存)
    pub saved_folder: Option<PathBuf>,
    /// 絞り込みフィルタ (§19.7)。変更時は自動的に検索を再実行する。
    pub filters: GlobalSearchFilters,
    /// アグリゲートビューのコンテナソート順 (v0.8.1)。既定は HitCount。
    pub sort_mode: ContainerSortMode,
    /// BS で戻ったとき直前に開いていたフォルダ/コンテナを再選択するためのヒント。
    /// `App::select_after_load` と用途は近いが、あちらは `load_folder` 経由で
    /// ファイル名 (String) で照合するのに対し、Ctrl+G drill-back は `load_folder`
    /// を経由せず full path 同一性で復元する必要があるため別フィールド。
    pub restore_select_path: Option<PathBuf>,
    /// Newer/Older ソート用の mtime 非同期取得 (review #9 対応)。
    /// `ensure_container_mtime_populated` が走るのが UI スレッドだったため、
    /// 5000+ コンテナを SMB share 越しに開くと数十秒フリーズした。worker thread に
    /// 投げ、結果は `poll_container_mtime_pending` で drain する。
    pub mtime_lookup_pending: Option<MtimeLookupPending>,
}

/// mtime 非同期取得のハンドル。`spawn_container_mtime_lookup` が作って
/// `mtime_lookup_pending` に格納、`poll_container_mtime_pending` が消費する。
pub struct MtimeLookupPending {
    pub cancel: Arc<AtomicBool>,
    pub rx: mpsc::Receiver<MtimeLookupResult>,
}

impl MtimeLookupPending {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Drop for MtimeLookupPending {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[derive(Debug, Clone)]
pub struct MtimeLookupResult {
    pub path: PathBuf,
    pub mtime: Option<i64>,
}

impl Default for GlobalSearchState {
    fn default() -> Self {
        Self {
            source: SearchSource::Metadata,
            accepted: SearchAccepted::Metadata { applied: None },
            active: false,
            metadata_draft: String::new(),
            everything_draft: String::new(),
            last_executed: String::new(),
            metadata_run: MetadataAppliedSpec::default(),
            run_sequence: 0,
            visibility: Default::default(),
            focus_request: false,
            has_focus: false,
            input_quiet: None,
            last_sort_at: None,
            pending: None,
            page_edit_prepare: None,
            containers: HashMap::new(),
            all_hits: Vec::new(),
            drill_branches: HashSet::new(),
            aggregate: false,
            aggregate_auto: true,
            drill: None,
            total_valid: 0,
            total_scanned: 0,
            done: false,
            truncated: false,
            reject_message: None,
            tag_bridge_suggestions: Vec::new(),
            saved_folder: None,
            filters: GlobalSearchFilters::default(),
            sort_mode: ContainerSortMode::HitCount,
            restore_select_path: None,
            mtime_lookup_pending: None,
        }
    }
}

/// 集約済みコンテナ (v1 トップレベルビュー用)。
#[derive(Clone, Debug)]
pub struct ContainerHit {
    pub path: PathBuf,
    pub kind: SearchContainerKind,
    pub hit_count: usize,
    /// 代表サムネ候補 (v0.8.1): ヒットのうち最初にサムネ表示可能だった 1 件。
    /// 画像拡張子ヒットがまったくない (= PDF メタ / フォルダ名ヒットだけ) コンテナは None のまま。
    pub representative: Option<ContainerRepresentative>,
    /// コンテナ (フォルダ / ZIP ファイル) の最終更新時刻 (UNIX 秒)。
    /// Newer/Older ソートで参照されるときに遅延取得される (fs::metadata 同期呼び出し)。
    /// HitCount / Name ソートでは使わないので埋まらない。
    pub mtime: Option<i64>,
}

/// Ctrl+G 結果ビューの並び順 (v0.8.1)。
/// 既定は HitCount (件数の多いコンテナから先に見せる)。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContainerSortMode {
    /// ヒット件数降順 → パス昇順 (既定)
    HitCount,
    /// パス昇順
    Name,
    /// mtime 降順 (新しい順)
    Newer,
    /// mtime 昇順 (古い順)
    Older,
}

impl ContainerSortMode {
    pub fn label(self) -> &'static str {
        match self {
            ContainerSortMode::HitCount => "件数順",
            ContainerSortMode::Name => "名前順",
            ContainerSortMode::Newer => "新しい順",
            ContainerSortMode::Older => "古い順",
        }
    }
}

pub const SORT_MODES: &[ContainerSortMode] = &[
    ContainerSortMode::HitCount,
    ContainerSortMode::Name,
    ContainerSortMode::Newer,
    ContainerSortMode::Older,
];

impl GlobalSearchState {
    pub(crate) fn clear_projection_branches(&mut self) {
        self.drill_branches.clear();
    }

    pub(crate) fn draft(&self) -> &str {
        match self.source {
            SearchSource::Metadata => &self.metadata_draft,
            SearchSource::Everything => &self.everything_draft,
        }
    }

    /// ユーザーに「まだ結果が確定していない」と見せるべき状態か。
    ///
    /// pending worker 実行中だけでなく、入力変更後の debounce 待ちも検索中として扱う。
    /// Ctrl+G を開いただけ / 空クエリ / reject 表示後 / 完了後は false。
    pub(crate) fn is_searching(&self) -> bool {
        if self.source == SearchSource::Everything {
            return matches!(self.pending, Some(SearchProducer::Everything { .. }));
        }
        self.active
            && (self.input_quiet.is_some()
                || (!self.done
                    && self.reject_message.is_none()
                    && (self.pending.is_some() || !self.metadata_run.query.trim().is_empty())))
    }

    /// 実効ビューを `aggregate` / `drill` から導出する (§4.3.1)。
    pub(crate) fn view(&self) -> GlobalSearchView {
        if matches!(self.accepted, SearchAccepted::Everything { .. }) {
            return GlobalSearchView::Flat;
        }
        if let Some(d) = &self.drill {
            GlobalSearchView::DrilledInto {
                container_root: d.container_root.clone(),
                current_path: d.current_path.clone(),
                is_zip: d.is_zip,
            }
        } else if self.aggregate {
            GlobalSearchView::Aggregated
        } else {
            GlobalSearchView::Flat
        }
    }

    /// ストリーミング中の自動ビュー切替 (§4.3.2)。`aggregate_auto` が立っている間は
    /// 総ヒット数が閾値を超えたら集約ビューへ自動で切り替える。`total_valid` は
    /// 増加一方なので実質「一覧 → 集約」の一方向遷移。ユーザーがトグル操作・結果
    /// 操作・ドリルインをすると `aggregate_auto` が false に倒れ、以降は手動操作のみ。
    pub(crate) fn maybe_auto_switch_aggregate(&mut self) {
        if self.aggregate_auto {
            self.aggregate = self.total_valid > AGGREGATE_AUTO_THRESHOLD;
        }
    }

    /// 新規検索を開始する (既存 pending があれば cancel してから)。
    pub fn reset_for_new_query(&mut self) {
        self.run_sequence = self.run_sequence.wrapping_add(1);
        // SearchHandle は Drop で cancel するので、take() だけで OK
        self.pending = None;
        self.page_edit_prepare = None;
        self.metadata_run = MetadataAppliedSpec::default();
        self.accepted = SearchAccepted::Metadata { applied: None };
        self.containers.clear();
        self.all_hits.clear();
        // 新クエリは一覧から開始し、自動切替を再有効化、drill state もリセット (§4.3.2)。
        self.aggregate = false;
        self.aggregate_auto = true;
        self.drill = None;
        self.total_valid = 0;
        self.total_scanned = 0;
        self.done = false;
        self.truncated = false;
        self.reject_message = None;
        self.tag_bridge_suggestions.clear();
        // **Codex P3-1 対応**: 旧クエリ向けの container mtime 取得 worker を cancel
        // (Drop impl が cancel flag を立てる)。旧 containers は上で .clear() 済みなので、
        // 旧 worker が SMB 越しに走り続けても結果は誰にも適用されない。
        // また `mtime_lookup_pending` が Some のまま居座ると、新クエリの
        // `ensure_container_mtime_populated` が pending 検出で early-return して
        // しまい、新 container 群の mtime ソートが始められなくなる。
        self.mtime_lookup_pending = None;
    }

    fn reset_for_refresh(&mut self) {
        let drill = self.drill.clone();
        let aggregate = self.aggregate;
        let aggregate_auto = self.aggregate_auto;
        self.reset_for_new_query();
        self.drill = drill;
        self.aggregate = aggregate;
        self.aggregate_auto = aggregate_auto;
    }

    /// All metadata hit batches have reached the canonical `all_hits` list.
    /// `in_flight` owns a View wish, not batch rating/delivery. It is deliberately
    /// excluded, preserving the completion condition used by drill reconciliation;
    /// consumers reading `all_hits` do not need to wait for the prepared view.
    pub(crate) fn metadata_results_settled(&self) -> bool {
        self.done
            && self
                .page_edit_prepare
                .as_ref()
                .is_none_or(|prepare| prepare.rated_batch_sequence == prepare.raw_batch_sequence)
    }

    #[cfg(test)]
    pub(crate) fn hold_metadata_rated_batch_for_test(&mut self, hits: Vec<GlobalHit>) {
        // Use the existing hold slot to expose Done before RatedBatch deterministically.
        // Releasing it feeds the real UI adoption handler, without a worker or sleeps.
        let (tx, _commands) = mpsc::channel();
        let (_outputs, rx) = mpsc::channel();
        self.page_edit_prepare = Some(SearchPageEditPrepare {
            tx,
            rx,
            cancel: Arc::new(AtomicBool::new(false)),
            next_sequence: 0,
            raw_batch_sequence: 1,
            rated_batch_sequence: 0,
            in_flight: None,
            desired: None,
            hold_ready_for_test: true,
            held_ready_for_test: Some(SearchPrepareOutput::RatedBatch(
                1,
                hits,
                SearchRatingProvenance {
                    stamp: crate::rating_db::RATING_WRITES.sample(),
                    session_generation: 0,
                },
            )),
            metrics: SearchPrepareTestMetrics::default(),
        });
    }

    /// Only a complete stream with all rated batches adopted proves missing hit scopes.
    /// An empty first batch, truncation or failure cannot move the current drill.
    fn reconcile_completed_drill(&mut self) -> bool {
        if !self.metadata_results_settled() || self.truncated || self.reject_message.is_some() {
            return false;
        }
        let Some(drill) = self.drill.as_ref() else {
            return false;
        };
        let container_has_hit = self.all_hits.iter().any(|hit| {
            if drill.is_zip {
                crate::folder_tree::path_eq(&parent_container(&hit.path).0, &drill.container_root)
            } else {
                !is_zip_hit_path(&hit.path)
                    && Path::new(&hit.path)
                        .parent()
                        .is_some_and(|parent| path_is_under_or_eq(parent, &drill.container_root))
            }
        });
        if !container_has_hit {
            // The existing derived view returns to Flat/Aggregated without another owner.
            self.drill = None;
            return true;
        }
        let drill = self.drill.as_mut().unwrap();
        // ZIP hit drill is the container's flat projection, not ZipNavState hierarchy.
        if drill.is_zip {
            return false;
        }
        let original = drill.current_path.clone();
        while !crate::folder_tree::path_eq(&drill.current_path, &drill.container_root) {
            let has_hit = self.all_hits.iter().any(|hit| {
                if is_zip_hit_path(&hit.path) {
                    return false;
                }
                Path::new(&hit.path)
                    .parent()
                    .is_some_and(|parent| path_is_under_or_eq(parent, &drill.current_path))
            });
            if has_hit {
                break;
            }
            let Some(parent) = drill
                .current_path
                .parent()
                .filter(|parent| path_is_under_or_eq(parent, &drill.container_root))
            else {
                break;
            };
            drill.current_path = parent.to_path_buf();
        }
        original != drill.current_path
    }

    /// 集約ロジック (docs §10.4.2): 1 ヒットをコンテナに追加 + 生データも保持
    pub(crate) fn accumulate_hit(&mut self, hit: &GlobalHit) {
        if !crate::global_search::search_hit_type_is_visible(&self.visibility, &hit.path, hit.kind)
        {
            return;
        }
        let (container_path, kind) = parent_container(&hit.path);
        let representative = image_representative_from_hit(&hit.path, hit.kind);
        let entry = self
            .containers
            .entry(search_path_key(&container_path))
            .or_insert_with(|| ContainerHit {
                path: container_path,
                kind,
                hit_count: 0,
                representative: None,
                mtime: None,
            });
        entry.hit_count += 1;
        // サムネ対象のヒットがまだ確定していなければ、今回の候補で埋める (先着優先)。
        if entry.representative.is_none() {
            entry.representative = representative;
        }
        // drill-down 用に生のヒットも保持 (path で後でフィルタする)
        self.all_hits.push(hit.clone());
    }
}

pub(crate) fn tag_bridge_suggestions_for_query(
    db: &crate::tags_db::TagsDb,
    query: &str,
    limit: usize,
) -> Vec<TagBridgeSuggestion> {
    if limit == 0 {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut seen_terms = HashSet::new();
    let mut seen_tags = HashSet::new();
    for token in crate::search_query::parse(query)
        .into_iter()
        .filter(|token| token.include)
    {
        let term = crate::tags_db::normalize_tag_display_name(&token.needle);
        let term_key = crate::tags_db::normalize_tag_key(&term);
        if term_key.is_empty() || !seen_terms.insert(term_key) {
            continue;
        }

        let candidates = match db.find_exact(&term) {
            Some(summary) => vec![summary],
            None => db.find_by_prefix(&term, limit),
        };
        for summary in candidates {
            if seen_tags.insert(summary.tag_key.clone()) {
                out.push(TagBridgeSuggestion {
                    tag: summary.tag,
                    tag_key: summary.tag_key,
                    count: summary.count,
                });
                if out.len() >= limit {
                    return out;
                }
            }
        }
    }
    out
}

/// ZIP 内エントリを示すヒットパス (`<zippath>\x1F<entry>`) かを判定する。
/// セパレータ文字は `search_norm::ZIP_ENTRY_SEP` (ASCII Unit Separator U+001F)。
/// この文字は通常のファイル名に含められないため、通常パスとの曖昧さは発生しない
/// (Codex P2 対応)。旧実装は `!` 区切りで、ファイル名に `!` を含むケース
/// (Eagle 生成ファイル / 親ディレクトリ / ZIP 名自体に `!`) と衝突していた。
/// INDEX_VERSION bump で旧データは自動再構築される。
fn split_zip_hit_path(hit_path: &str) -> Option<(&str, &str)> {
    hit_path.split_once(crate::search_norm::ZIP_ENTRY_SEP)
}

fn is_zip_hit_path(hit_path: &str) -> bool {
    split_zip_hit_path(hit_path).is_some()
}

/// GlobalHit のパスから「サムネ表示できる代表」の情報を抽出する。
///
/// 画像ファイル / ZIP 内画像 / PDF ファイルのいずれかならサムネイル化できるため
/// 代表として採用する。それ以外 (未対応拡張子 / フォルダ名ヒットのみ) は None。
fn image_representative_from_hit(
    hit_path: &str,
    kind: IndexKind,
) -> Option<ContainerRepresentative> {
    if matches!(kind, IndexKind::Zip | IndexKind::Folder) {
        return None;
    }
    let (file_part, entry) = match split_zip_hit_path(hit_path) {
        Some((zip, ent)) => (zip, Some(ent.to_string())),
        None => (hit_path, None),
    };
    // ZIP エントリなら entry 側、通常ファイルなら file_part から拡張子を取る
    let name_for_ext = entry.as_deref().unwrap_or(file_part);
    let ext = Path::new(name_for_ext)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)?;
    // PDF は 1 ページ目をサムネに。ScanSnap 等 PDF だらけのフォルダでも
    // コンテナに画像アイコンだけでなく中身プレビューが出るようになる。
    if crate::folder_tree::is_paged_document_path(Path::new(file_part)) {
        return Some(ContainerRepresentative {
            path: PathBuf::from(file_part),
            zip_entry: None,
            pdf_page: Some(0),
        });
    }
    let supported = if entry.is_some() {
        crate::folder_tree::is_member_image_ext(&ext)
    } else {
        crate::folder_tree::is_recognized_image_ext(&ext)
    };
    if !supported {
        return None;
    }
    Some(ContainerRepresentative {
        path: PathBuf::from(file_part),
        zip_entry: entry,
        pdf_page: None,
    })
}

/// ヒット path から親コンテナを決定する (docs §10.4.2)。
/// - ZIP エントリ (`<zippath>\u{1F}<entry>` 形式、[`crate::search_norm::ZIP_ENTRY_SEP`])
///   → ZIP ファイルパス
/// - 通常ファイル → 親フォルダパス
fn parent_container(hit_path: &str) -> (PathBuf, SearchContainerKind) {
    if let Some((zip_part, _entry)) = split_zip_hit_path(hit_path) {
        return (PathBuf::from(zip_part), SearchContainerKind::Zip);
    }
    let p = PathBuf::from(hit_path);
    if let Some(parent) = p.parent() {
        (parent.to_path_buf(), SearchContainerKind::Folder)
    } else {
        (p, SearchContainerKind::Folder)
    }
}

/// `GlobalHit.path` を `RatingDb` のキー (= `App::rating_path_key` 互換) に変換する。
///
/// - ZIP エントリ (`<zip>\x1F<entry>`) → `<normalize(zip)>::<lower(entry)>`
///   (= `page_path_key` の ZipImage 形式)
/// - 通常ファイル / PDF / フォルダ → `normalize(path)`
///   (= `page_path_key` の Image 形式 / コンテナ rating_path_key と同じ)
///
/// PDF はファイル単位で索引されているのでコンテナ★を引く。
/// ZIP 内画像はページ★を引く。
pub(crate) fn hit_rating_key(hit_path: &str) -> String {
    if let Some((zip_part, entry)) = split_zip_hit_path(hit_path) {
        crate::adjustment_db::zip_entry_key(Path::new(zip_part), entry)
    } else {
        crate::adjustment_db::normalize_path(Path::new(hit_path))
    }
}

/// Ctrl+G drilled view: `current_path` の直下サブフォルダごとに、配下ヒットの
/// per-★ 件数 (★なし..★5、6 バケット) を集計する。`folder_rating_match` から
/// 引かれて、フォルダ右下のフィルタ件数バッジに表示される。
///
/// rating_filter は適用しない (バッジ表示時に rating_filter を当てるため、ここでは
/// 全 raw 件数を返す)。ZIP コンテナを drilled-in している (is_zip=true) ときは
/// サブフォルダの概念がないので空マップを返す。
fn compute_drilled_subfolder_counts(
    state: &GlobalSearchState,
    current_path: &Path,
    is_zip: bool,
) -> HashMap<String, [u32; 6]> {
    if is_zip {
        return HashMap::new();
    }
    let mut sub_counts: HashMap<String, [u32; 6]> = HashMap::new();
    for h in &state.all_hits {
        if is_zip_hit_path(&h.path) {
            continue;
        }
        let hp = PathBuf::from(&h.path);
        let Some(hp_parent) = hp.parent() else {
            continue;
        };
        if !path_is_under_or_eq(hp_parent, current_path) {
            continue;
        }
        // 直下のヒットはサブフォルダバッジに含めない (current_path 自身のバッジは出さない)
        if crate::folder_tree::path_eq(hp_parent, current_path) {
            continue;
        }
        let rel = match relative_search_path(hp_parent, current_path) {
            Some(r) => r,
            None => continue,
        };
        if let Some(first) = rel.components().next() {
            let child = current_path.join(first.as_os_str());
            let bucket = h.stars.min(5) as usize;
            sub_counts
                .entry(crate::adjustment_db::normalize_path(&child))
                .or_insert([0u32; 6])[bucket] += 1;
        }
    }
    // App 側のキー形式 (= folder_rating_counts と同じ正規化文字列) に合わせる
    sub_counts
}

/// 指定したモードで ContainerHit をソートして返す。
/// Newer/Older 時は `mtime` フィールドを使うので、呼び出し側は
/// [`ensure_container_mtime_populated`] で事前に埋めておくこと。
pub fn sort_containers_with_mode(
    containers: &HashMap<PathBuf, ContainerHit>,
    mode: ContainerSortMode,
) -> Vec<ContainerHit> {
    let mut v: Vec<ContainerHit> = containers.values().cloned().collect();
    match mode {
        ContainerSortMode::HitCount => v.sort_by(|a, b| {
            b.hit_count
                .cmp(&a.hit_count)
                .then_with(|| a.path.cmp(&b.path))
        }),
        ContainerSortMode::Name => v.sort_by(|a, b| a.path.cmp(&b.path)),
        ContainerSortMode::Newer => v.sort_by(|a, b| {
            // mtime 不明 (None) は「最古」扱いで末尾に送る
            let ka = a.mtime.unwrap_or(i64::MIN);
            let kb = b.mtime.unwrap_or(i64::MIN);
            kb.cmp(&ka).then_with(|| a.path.cmp(&b.path))
        }),
        ContainerSortMode::Older => v.sort_by(|a, b| {
            let ka = a.mtime.unwrap_or(i64::MAX);
            let kb = b.mtime.unwrap_or(i64::MAX);
            ka.cmp(&kb).then_with(|| a.path.cmp(&b.path))
        }),
    }
    v
}

/// Newer/Older ソートのために、mtime 未取得のコンテナの fs::metadata 取得を **worker
/// thread に依頼する** (review #9 対応)。`HitCount` / `Name` モードでは何もしない。
///
/// **ストリーミング中 (`state.done == false`) はスキップする** (Codex P3 対応):
/// 検索結果が逐次 append されるたびに本関数が呼ばれるため、そのタイミングで毎回
/// 新コンテナ全部に fs::metadata を掛けると HDD / ネットワーク / 大量お気に入り環境
/// で UI がカクつく。ストリーム完了時 (done=true → rebuild) に 1 回まとめて取得し、
/// 以降はキャッシュが効くので `sort_mode` 切替は即時反映になる。ストリーミング中の
/// Newer/Older ソートは mtime 不明のため path 順で並ぶが、done 後に正しい順序へ snap する。
///
/// **worker offload (review #9)**: 旧実装は UI スレッドで `fs::metadata` を全件
/// 同期実行していたため、5000 コンテナを SMB share 越しに開くと UI が数十秒
/// フリーズしていた。本実装は worker thread に投げ、結果を mpsc 経由で
/// `App::poll_container_mtime_pending` が drain する。すべて drain しきった
/// ところで rebuild がもう 1 度走り、新しい mtime でソートされる。
pub fn ensure_container_mtime_populated(state: &mut GlobalSearchState) {
    if !matches!(
        state.sort_mode,
        ContainerSortMode::Newer | ContainerSortMode::Older
    ) {
        // **Codex P3-3 対応**: ユーザーが Newer/Older から HitCount/Name へソートを
        // 戻した瞬間、走行中の mtime worker は結果が利用されないので止める。Drop impl が
        // cancel flag を立てて、SMB 越しの fs::metadata ループと毎フレーム repaint
        // (poll_container_mtime_pending 由来) を即座に停止する。
        state.mtime_lookup_pending = None;
        return;
    }
    if !state.done {
        return;
    }
    if state.mtime_lookup_pending.is_some() {
        return;
    }
    let missing: Vec<PathBuf> = state
        .containers
        .values()
        .filter(|c| c.mtime.is_none())
        .map(|c| c.path.clone())
        .collect();
    if missing.is_empty() {
        return;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel::<MtimeLookupResult>();
    let cancel_for_worker = Arc::clone(&cancel);
    let spawn_result = std::thread::Builder::new()
        .name("container-mtime-lookup".into())
        .spawn(move || {
            for path in missing {
                if cancel_for_worker.load(Ordering::Relaxed) {
                    break;
                }
                let mtime = std::fs::metadata(&path)
                    .ok()
                    .map(|m| crate::ui_helpers::mtime_secs(&m));
                if tx.send(MtimeLookupResult { path, mtime }).is_err() {
                    // 受信側が drop された → cancel と同義
                    break;
                }
            }
            // tx drop → rx は Disconnected を返す = 完了サイン
        });
    match spawn_result {
        Ok(_) => {
            state.mtime_lookup_pending = Some(MtimeLookupPending { cancel, rx });
        }
        Err(e) => {
            crate::logger::log(format!(
                "container-mtime-lookup: failed to spawn worker: {e}"
            ));
        }
    }
}

// -----------------------------------------------------------------------
// 絞り込みビュー (DrilledInto) 用のアイテム構築ヘルパ
// -----------------------------------------------------------------------

/// Aggregated view の items + image_metas を組み立てる。
pub(crate) fn build_aggregated_items(
    state: &mut GlobalSearchState,
) -> (Vec<GridItem>, Vec<Option<(i64, i64)>>) {
    // Newer/Older ソートのとき mtime を遅延取得 (初回のみ fs::metadata 同期呼び出し)。
    ensure_container_mtime_populated(state);
    build_aggregated_items_prepared(state)
}

fn build_aggregated_items_prepared(
    state: &GlobalSearchState,
) -> (Vec<GridItem>, Vec<Option<(i64, i64)>>) {
    let containers = sort_containers_with_mode(&state.containers, state.sort_mode);
    let items: Vec<GridItem> = containers
        .iter()
        .map(|c| GridItem::SearchContainer {
            path: c.path.clone(),
            kind: c.kind,
            hit_count: c.hit_count,
            representative: c.representative.clone(),
        })
        .collect();
    // 代表サムネを出すコンテナの場合、thumb_loader は `image_metas[i]` が Some で
    // ないと enqueue 前に skip してしまう (`app.rs` の keep_start..keep_end ループ)。
    // build_drilled_items と同じ方針で placeholder `(0, 0)` を使う:
    // キャッシュキーはパスを含むので衝突せず、mtime ベースの invalidate が効かない
    // 副作用は一時ビューのため許容 (通常フォルダ閲覧で新しいサムネに差し替わる)。
    // representative が None のコンテナは make_load_request が None を返すので
    // placeholder があっても何も起きない。
    let placeholder = Some((0_i64, 0_i64));
    let image_metas: Vec<Option<(i64, i64)>> = vec![placeholder; items.len()];
    (items, image_metas)
}

/// Flat (一覧) view の items + image_metas を組み立てる
/// (docs/search-container-item-redesign.md §4.3.1)。
///
/// `state.all_hits` を走査して各ヒットを `GridItem::{Image, PdfFile, Video, Audio}` に変換し、
/// メインの `sort_order` で一律ソートする。ZIP 内画像ヒットはアイテム索引に存在しない
/// が (§3.2)、stale な索引が残るケースに備えて防御的にスキップする。
/// 直接のヒットは取得済みの署名を表示・サムネイルへ渡し、
/// UI スレッドでの `fs::metadata` 同期呼び出しは避ける。
pub(crate) fn build_flat_items(
    state: &GlobalSearchState,
    sort_order: crate::settings::SortOrder,
    rating_filter: &[bool; 6],
    seed: u64,
) -> (Vec<GridItem>, Vec<Option<(i64, i64)>>) {
    build_flat_items_with_recipe(state, sort_order, rating_filter, &Default::default(), seed)
}

fn build_flat_items_with_recipe(
    state: &GlobalSearchState,
    sort_order: crate::settings::SortOrder,
    rating_filter: &[bool; 6],
    recipe: &crate::rating_membership::RatingPreviewRecipe,
    seed: u64,
) -> (Vec<GridItem>, Vec<Option<(i64, i64)>>) {
    let sort_order = without_lazy_metric_order(sort_order);
    let request =
        crate::rating_sort::ListingOrderRequest::from_sort(sort_order, Default::default(), seed);
    let rf_active = !rating_filter.iter().all(|&b| b);
    // (GridItem, basename, sort metadata) を集めてからまとめてソートする。
    let mut rows: Vec<(GridItem, String, crate::settings::ListingSortMetadata)> =
        Vec::with_capacity(state.all_hits.len());
    for h in &state.all_hits {
        // ZIP 内エントリはアイテム索引対象外 (§3.2)。stale index 対策で防御的にスキップ。
        if is_zip_hit_path(&h.path) {
            continue;
        }
        if rf_active && !recipe.allows(&hit_rating_key(&h.path), h.stars, rating_filter) {
            continue;
        }
        let p = PathBuf::from(&h.path);
        let Some(item) = grid_item_from_fs_hit_path(&p, h.kind) else {
            continue;
        };
        let basename = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        rows.push((
            item,
            basename,
            crate::settings::ListingSortMetadata::new(h.mtime, h.file_size),
        ));
    }
    let mut keyed_rows: Vec<_> = rows
        .into_iter()
        .map(|row| {
            let path =
                (sort_order == crate::settings::SortOrder::Shuffle).then(|| row.0.display_path());
            let key = match path.as_deref() {
                Some(path) => request.row_key(&row.1, Path::new(path)),
                None => sort_order.row_key_without_shuffle(&row.1),
            };
            (row, key, path)
        })
        .collect();
    keyed_rows.sort_by(|(a, ak, a_path), (b, bk, b_path)| {
        sort_order
            .compare_listing_keys(ak, a.2, bk, b.2)
            .then_with(|| a_path.cmp(b_path))
    });
    rows = keyed_rows.into_iter().map(|(row, _, _)| row).collect();
    let image_metas = rows
        .iter()
        .map(|(item, _, meta)| fs_hit_thumbnail_meta(item, *meta))
        .collect();
    let items: Vec<GridItem> = rows.into_iter().map(|(it, _, _)| it).collect();
    (items, image_metas)
}

/// DrilledInto view の items + image_metas を組み立てる。
///
/// `current_path` 直下のヒット (Image/ZipImage) と、`current_path` の直下でヒットを
/// 含む子フォルダ (Folder 枝、件数バッジ付き) だけを並べる。ヒットを含まない枝は
/// 枝刈りされる。
///
/// 直接のヒットは表示・サムネイルにもSTORED署名を引き継ぐ。検索枝は従来のplaceholder。
/// 並べ替えも worker が得た `GlobalHit::{mtime,file_size}` を使い、UI thread のstatは増やさない。
#[cfg(test)]
pub(crate) fn build_drilled_items(
    state: &GlobalSearchState,
    current_path: &Path,
    is_zip: bool,
    sort_order: crate::settings::SortOrder,
    rating_filter: &[bool; 6],
    seed: u64,
) -> (Vec<GridItem>, Vec<Option<(i64, i64)>>) {
    let (items, metas, _) = build_drilled_items_with_recipe(
        state,
        current_path,
        is_zip,
        sort_order,
        rating_filter,
        &Default::default(),
        seed,
    );
    (items, metas)
}

fn build_drilled_items_with_recipe(
    state: &GlobalSearchState,
    current_path: &Path,
    is_zip: bool,
    sort_order: crate::settings::SortOrder,
    rating_filter: &[bool; 6],
    recipe: &crate::rating_membership::RatingPreviewRecipe,
    seed: u64,
) -> (Vec<GridItem>, Vec<Option<(i64, i64)>>, HashSet<PathBuf>) {
    let sort_order = without_lazy_metric_order(sort_order);
    let request =
        crate::rating_sort::ListingOrderRequest::from_sort(sort_order, Default::default(), seed);
    if is_zip {
        let (items, metas) =
            build_drilled_zip_items_with_recipe(state, current_path, rating_filter, recipe);
        return (items, metas, HashSet::new());
    }
    // ── 通常フォルダ配下の絞り込み ──
    // rating_filter が全 ON なら絞り込みスキップ (高速 path)。
    // App::rating_filter_active と同じ判定式を使う (固定 [bool; 6] へのアクセスなので
    // 自動ベクトル化された ~1ns、ヘルパー化するメリットなし)。
    let rf_active = !rating_filter.iter().all(|&b| b);
    let mut direct_files: Vec<(PathBuf, IndexKind, crate::settings::ListingSortMetadata)> =
        Vec::new();
    // 直下子フォルダ → その配下のヒット件数 (rating_filter 通過後)
    let mut sub_counts: HashMap<PathBuf, (PathBuf, usize)> = HashMap::new();

    for h in &state.all_hits {
        if is_zip_hit_path(&h.path) {
            continue; // ZIP ヒットはスキップ
        }
        // rating_filter で弾く。直下ファイルもサブフォルダ件数も同じルールで絞る
        // ことで、バッジ件数 (= ここで数える件数) と grid 表示 (= rebuild_visible_indices
        // が同じ rating_filter で再フィルタする件数) が一致する。
        if rf_active && !recipe.allows(&hit_rating_key(&h.path), h.stars, rating_filter) {
            continue;
        }
        let hp = PathBuf::from(&h.path);
        let Some(hp_parent) = hp.parent() else {
            continue;
        };
        // current_path の配下でなければ無関係
        if !path_is_under_or_eq(hp_parent, current_path) {
            continue;
        }
        if crate::folder_tree::path_eq(hp_parent, current_path) {
            direct_files.push((
                hp,
                h.kind,
                crate::settings::ListingSortMetadata::new(h.mtime, h.file_size),
            ));
        } else {
            // current_path の直下の子フォルダ名を拾う
            let rel = match relative_search_path(hp_parent, current_path) {
                Some(r) => r,
                None => continue,
            };
            if let Some(first) = rel.components().next() {
                let child = current_path.join(first.as_os_str());
                sub_counts
                    .entry(search_path_key(&child))
                    .or_insert((child, 0))
                    .1 += 1;
            }
        }
    }

    // A surviving search branch takes precedence over the direct folder-book hit.
    direct_files.retain(|(path, kind, _)| {
        *kind != IndexKind::Folder || !sub_counts.contains_key(&search_path_key(path))
    });
    let drill_branches = sub_counts.values().map(|(path, _)| path.clone()).collect();
    // サブフォルダ (Folder) を名前昇順 → 続いて直下ファイル (Image) を名前昇順
    let mut sub_vec: Vec<(PathBuf, usize)> = sub_counts.into_values().collect();
    if sort_order.is_size() || sort_order == crate::settings::SortOrder::Shuffle {
        let mut keyed = sub_vec
            .into_iter()
            .map(|row| {
                let name = row
                    .0
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("");
                let key = if sort_order == crate::settings::SortOrder::Shuffle {
                    request.row_key(name, &row.0)
                } else {
                    sort_order.row_key_without_shuffle(name)
                };
                (row, key)
            })
            .collect::<Vec<_>>();
        keyed.sort_by(|(a, ak), (b, bk)| {
            let meta = crate::settings::ListingSortMetadata::new(0, None);
            sort_order
                .compare_listing_keys(ak, meta, bk, meta)
                .then_with(|| a.0.cmp(&b.0))
        });
        sub_vec = keyed.into_iter().map(|(row, _)| row).collect();
    } else {
        // 非サイズ順は従来のPathBuf順をexact維持する。
        sub_vec.sort_by(|a, b| a.0.cmp(&b.0));
    }
    let mut keyed = direct_files
        .into_iter()
        .map(|row| {
            let name = row
                .0
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            let key = if sort_order == crate::settings::SortOrder::Shuffle {
                request.row_key(name, &row.0)
            } else {
                sort_order.row_key_without_shuffle(name)
            };
            (row, key)
        })
        .collect::<Vec<_>>();
    keyed.sort_by(|(a, ak), (b, bk)| {
        sort_order
            .compare_listing_keys(ak, a.2, bk, b.2)
            .then_with(|| {
                if sort_order == crate::settings::SortOrder::Shuffle {
                    a.0.cmp(&b.0)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
    });
    let direct_files = keyed.into_iter().map(|(row, _)| row).collect::<Vec<_>>();

    let mut items: Vec<GridItem> = Vec::with_capacity(sub_vec.len() + direct_files.len());
    let mut image_metas: Vec<Option<(i64, i64)>> = Vec::with_capacity(items.capacity());

    // Search branches are structural rows, not direct hits with an indexed stamp.
    let placeholder = Some((0_i64, 0_i64));
    for (sub_path, _hits) in &sub_vec {
        items.push(GridItem::Folder(sub_path.clone()));
        image_metas.push(placeholder);
    }
    for (f, kind, meta) in &direct_files {
        let Some(item) = grid_item_from_fs_hit_path(f, *kind) else {
            continue;
        };
        image_metas.push(fs_hit_thumbnail_meta(&item, *meta));
        items.push(item);
    }

    (items, image_metas, drill_branches)
}

/// Direct hits share their indexed source stamp between thumbnail requests and
/// file-size display. Preserve the legacy media placeholder only when the index
/// has no size; direct books still require a known stamp for their thumbnail path.
fn fs_hit_thumbnail_meta(
    item: &GridItem,
    meta: crate::settings::ListingSortMetadata,
) -> Option<(i64, i64)> {
    match item {
        GridItem::ZipFile(_) | GridItem::ConvertibleArchive { .. } | GridItem::Folder(_) => {
            meta.file_size.map(|size| (meta.mtime, size))
        }
        _ => Some(meta.file_size.map_or((0, 0), |size| (meta.mtime, size))),
    }
}

fn build_drilled_zip_items_with_recipe(
    state: &GlobalSearchState,
    zip_path: &Path,
    rating_filter: &[bool; 6],
    recipe: &crate::rating_membership::RatingPreviewRecipe,
) -> (Vec<GridItem>, Vec<Option<(i64, i64)>>) {
    let zip_key = crate::search_index_db::normalize_path(zip_path);
    let rf_active = !rating_filter.iter().all(|&b| b);
    // sync I/O 除去 (フォルダ版と同じ理由)。
    let placeholder = Some((0_i64, 0_i64));
    // 上限 = 同じ ZIP の全ヒット。pre-allocate でリアロケを抑える。
    let cap = state.all_hits.len();
    let mut items: Vec<GridItem> = Vec::with_capacity(cap);
    let mut image_metas: Vec<Option<(i64, i64)>> = Vec::with_capacity(cap);
    for h in &state.all_hits {
        let Some((zip_part, entry)) = split_zip_hit_path(&h.path) else {
            continue;
        };
        if crate::search_index_db::normalize_path(Path::new(zip_part)) != zip_key {
            continue;
        }
        if rf_active && !recipe.allows(&hit_rating_key(&h.path), h.stars, rating_filter) {
            continue;
        }
        items.push(GridItem::ZipImage {
            zip_path: zip_path.to_path_buf(),
            entry_name: entry.to_string(),
        });
        image_metas.push(placeholder);
    }
    (items, image_metas)
}

fn search_item_rating_key(item: &GridItem) -> Option<String> {
    match item {
        GridItem::ZipImage {
            zip_path,
            entry_name,
        } => Some(crate::adjustment_db::zip_entry_key(zip_path, entry_name)),
        _ => crate::rating_sort::physical_item_key(item),
    }
}

fn retain_search_survivor_order_and_append_candidates(
    items: &mut Vec<GridItem>,
    image_metas: &mut Vec<Option<(i64, i64)>>,
    survivors: &[String],
) {
    let candidates = std::mem::take(items)
        .into_iter()
        .zip(std::mem::take(image_metas))
        .collect::<Vec<_>>();
    let positions = survivors
        .iter()
        .enumerate()
        .map(|(i, key)| (key.as_str(), i))
        .collect::<HashMap<_, _>>();
    let mut retained = Vec::new();
    let mut added = Vec::new();
    for (item, meta) in candidates {
        if let Some(&position) = positions.get(item.perf_key().as_str()) {
            retained.push((position, item, meta));
        } else {
            added.push((item, meta));
        }
    }
    retained.sort_by_key(|(position, _, _)| *position);
    for (_, item, meta) in retained {
        items.push(item);
        image_metas.push(meta);
    }
    for (item, meta) in added {
        items.push(item);
        image_metas.push(meta);
    }
}

fn search_rating_keys_for_view(state: &GlobalSearchState, view: &GlobalSearchView) -> Vec<String> {
    let mut keys = state
        .all_hits
        .iter()
        .map(|hit| hit_rating_key(&hit.path))
        .collect::<Vec<_>>();
    if let GlobalSearchView::DrilledInto {
        current_path,
        is_zip: false,
        ..
    } = view
    {
        for hit in &state.all_hits {
            if is_zip_hit_path(&hit.path) {
                continue;
            }
            let path = Path::new(&hit.path);
            let Some(parent) = path.parent() else {
                continue;
            };
            if !path_is_under_or_eq(parent, current_path)
                || crate::folder_tree::path_eq(parent, current_path)
            {
                continue;
            }
            if let Some(relative) = relative_search_path(parent, current_path)
                && let Some(first) = relative.components().next()
            {
                keys.push(crate::adjustment_db::normalize_path(
                    &current_path.join(first.as_os_str()),
                ));
            }
        }
    }
    keys.sort_unstable();
    keys.dedup();
    keys
}

#[cfg(test)]
fn sort_search_items_by_rating(
    items: &mut Vec<GridItem>,
    image_metas: &mut Vec<Option<(i64, i64)>>,
    view: &GlobalSearchView,
    spec: crate::rating_sort::RatingSortSpec,
    facts: &crate::rating_db::CompleteRatingFacts,
) {
    let values = facts
        .iter_requested_ratings()
        .map(|(key, stars)| (key.to_owned(), stars))
        .collect();
    sort_search_items_by_rating_values(items, image_metas, view, spec, &values);
}

fn sort_search_items_by_rating_values(
    items: &mut Vec<GridItem>,
    image_metas: &mut Vec<Option<(i64, i64)>>,
    view: &GlobalSearchView,
    spec: crate::rating_sort::RatingSortSpec,
    values: &HashMap<String, u8>,
) {
    let rows = std::mem::take(items)
        .into_iter()
        .zip(std::mem::take(image_metas))
        .map(|(item, meta)| {
            let key = search_item_rating_key(&item)
                .map(|key| {
                    crate::rating_sort::RatingSortKey::supported(values[&key])
                        .expect("rating is clamped")
                })
                .unwrap_or(crate::rating_sort::RatingSortKey::Unsupported);
            let name = crate::filename_sort::SortNameKey::file_name(item.name().as_ref());
            let category = if matches!(view, GlobalSearchView::DrilledInto { is_zip: false, .. })
                && matches!(item, GridItem::Folder(_))
            {
                0u8
            } else {
                1u8
            };
            (item, meta, key, name, category)
        })
        .collect::<Vec<_>>();
    let mut rows = rows;
    rows.sort_by(|a, b| {
        a.4.cmp(&b.4)
            .then_with(|| spec.compare(a.2, &a.3, b.2, &b.3))
    });
    for (item, meta, _, _, _) in rows {
        items.push(item);
        image_metas.push(meta);
    }
}

/// `child` が `ancestor` と等しいか配下にあれば true。
fn path_is_under_or_eq(child: &Path, ancestor: &Path) -> bool {
    search_path_key(child).starts_with(search_path_key(ancestor))
}

/// Search identities keep the existing normalized key; visible paths stay untouched.
fn search_path_key(path: &Path) -> PathBuf {
    PathBuf::from(crate::search_index_db::normalize_path(path))
}

fn relative_search_path(child: &Path, ancestor: &Path) -> Option<PathBuf> {
    path_is_under_or_eq(child, ancestor).then(|| {
        // Component-boundary identity was checked above. Slice components, not bytes,
        // so casing/separator differences cannot change the retained suffix spelling.
        child
            .components()
            .skip(ancestor.components().count())
            .collect()
    })
}

/// Ctrl+G の通常 FS ヒットを表示用 GridItem へ変換する共通境界。
///
/// Flat / DrilledInto の両経路が同じ分類を使うことで、音声を未知画像へフォールバック
/// させず `GridItem::Audio` として音楽ビューの open 経路へ渡す。
fn grid_item_from_fs_hit_path(path: &Path, kind: IndexKind) -> Option<GridItem> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match kind {
        IndexKind::Folder => Some(GridItem::Folder(path.to_path_buf())),
        IndexKind::Zip => match crate::archive_converter::ArchiveFormat::from_extension(&ext) {
            Some(format) => Some(GridItem::ConvertibleArchive {
                path: path.to_path_buf(),
                format,
            }),
            None if crate::folder_tree::is_zip_extension(&ext) => {
                Some(GridItem::ZipFile(path.to_path_buf()))
            }
            None => None,
        },
        IndexKind::Pdf => Some(GridItem::PdfFile(path.to_path_buf())),
        IndexKind::Video => Some(GridItem::Video(path.to_path_buf())),
        IndexKind::Audio => Some(GridItem::Audio(path.to_path_buf())),
        IndexKind::Image => Some(GridItem::Image(path.to_path_buf())),
    }
}

/// フルスクリーンで開ける image-like アイテムか。Ctrl+↑↓ の飛び先判定に使う。
fn is_fullscreen_target(item: Option<&GridItem>) -> bool {
    matches!(
        item,
        Some(GridItem::Image(_))
            | Some(GridItem::Video(_))
            | Some(GridItem::Audio(_))
            | Some(GridItem::ZipImage { .. })
            | Some(GridItem::PdfPage { .. })
    )
}

/// `container_root` 配下でヒットを含むフォルダを DFS 順で列挙する。
/// 先頭は常に `container_root` 自身。
pub(crate) fn collect_hit_folders_dfs(
    all_hits: &[GlobalHit],
    container_root: &Path,
) -> Vec<PathBuf> {
    // ヒットの直上フォルダ + その container_root までの祖先を全部集める
    let mut folders = std::collections::BTreeMap::<PathBuf, PathBuf>::new();
    folders.insert(
        search_path_key(container_root),
        container_root.to_path_buf(),
    );
    for h in all_hits {
        if is_zip_hit_path(&h.path) {
            continue; // ZIP ヒットはスキップ (container_root が ZIP のときは未対応)
        }
        let hp = PathBuf::from(&h.path);
        let Some(mut cur) = hp.parent().map(Path::to_path_buf) else {
            continue;
        };
        while path_is_under_or_eq(&cur, container_root) {
            folders
                .entry(search_path_key(&cur))
                .or_insert_with(|| cur.clone());
            if crate::folder_tree::path_eq(&cur, container_root) {
                break;
            }
            match cur.parent() {
                Some(parent) => cur = parent.to_path_buf(),
                None => break,
            }
        }
    }
    // PathBuf の lexicographic 順 = DFS pre-order (親 < 子、兄弟は名前順) になる
    folders.into_values().collect()
}

/// `replace_search_view_items` でストリーミング rebuild 間にサムネを使い回すための
/// 識別キー。GridItem の表示同一性 (= 同じテクスチャが使えるか) を表現する。
/// Aggregated/SearchContainer は representative が変わると別物扱いにし、ZipImage /
/// PdfPage は zip 本体パス + entry/page 番号で識別する。
///
/// `GridItem::perf_key()` (`grid_item.rs`) と似ているが意図が違う:
/// - `perf_key` は perf ログ用の安定 ID で、SearchContainer の representative は無視する
/// - こちらはテクスチャ再利用の判定なので、representative が切り替わったら別キー扱いにして
///   再生成させる必要がある
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(crate) enum ThumbReuseKey {
    Folder(PathBuf),
    Image(PathBuf),
    Video(PathBuf),
    Audio(PathBuf),
    ZipFile(PathBuf),
    PdfFile(PathBuf),
    Archive(PathBuf),
    /// SearchContainer は representative も含めて識別。代表ヒットが変わったら
    /// 別テクスチャを再生成させる (古い代表サムネを残さない)。
    Container(
        PathBuf,
        SearchContainerKind,
        Option<ContainerRepresentative>,
    ),
    ZipImage(PathBuf, String),
    PdfPage(PathBuf, u32),
}

pub(crate) fn thumb_reuse_key(item: &GridItem) -> Option<ThumbReuseKey> {
    match item {
        GridItem::Folder(p) => Some(ThumbReuseKey::Folder(p.clone())),
        GridItem::Image(p) => Some(ThumbReuseKey::Image(p.clone())),
        GridItem::Video(p) => Some(ThumbReuseKey::Video(p.clone())),
        // Audio はテクスチャを持たないが、この key は streaming rebuild 時の選択・
        // チェック状態の内容追従にも使う。
        GridItem::Audio(p) => Some(ThumbReuseKey::Audio(p.clone())),
        GridItem::ZipFile(p) => Some(ThumbReuseKey::ZipFile(p.clone())),
        GridItem::PdfFile(p) => Some(ThumbReuseKey::PdfFile(p.clone())),
        GridItem::ConvertibleArchive { path, .. } => Some(ThumbReuseKey::Archive(path.clone())),
        GridItem::SearchContainer {
            path,
            kind,
            representative,
            ..
        } => Some(ThumbReuseKey::Container(
            path.clone(),
            *kind,
            representative.clone(),
        )),
        GridItem::ZipImage {
            zip_path,
            entry_name,
            ..
        } => Some(ThumbReuseKey::ZipImage(
            zip_path.clone(),
            entry_name.clone(),
        )),
        GridItem::PdfPage {
            pdf_path, page_num, ..
        } => Some(ThumbReuseKey::PdfPage(pdf_path.clone(), *page_num)),
        // ZipDir / Stack は Ctrl+G 検索結果には出ない (通常フォルダ閲覧専用)。
        // 検索 rebuild の reuse 対象外 (スタックの drill/back は install_new_items 経由で
        // この関数を通らない)。
        GridItem::ZipDir { .. }
        | GridItem::Stack { .. }
        | GridItem::CollectionPlaceholder { .. } => None,
    }
}

// -----------------------------------------------------------------------
// App 側との連携 (impl App 拡張)
// -----------------------------------------------------------------------

fn search_prepare_worker(
    rx: mpsc::Receiver<SearchPrepareCommand>,
    tx: mpsc::Sender<SearchPrepareOutput>,
    cancel: Arc<AtomicBool>,
    ctx: egui::Context,
    available: crate::app::page_edit_snapshot::PageEditAvailability,
    visibility: crate::file_type_visibility::FileTypeVisibility,
    sidecar_settings: crate::settings::Settings,
    mut resources: SearchMetadataResources,
) {
    let mut state = GlobalSearchState::default();
    let mut archive_visibility =
        crate::archive_visibility::ArchiveVisibilityProjection::new(&visibility, &cancel);
    state.visibility = visibility.clone();
    let mut rating_overlay = HashMap::<String, u8>::new();
    let mut rating_session_generation = 0;
    let mut rating_cache: Option<(
        crate::page_edit_write_epoch::WriteStamp,
        Vec<String>,
        HashMap<String, u8>,
        bool,
    )> = None;
    let mut snapshot = crate::app::page_edit_snapshot::PageEditSnapshot::default();
    let mut queried = HashSet::new();
    #[cfg(test)]
    let mut lookup_passes = 0usize;
    #[cfg(test)]
    let mut looked_up_keys = 0usize;
    let mut cache_completion = crate::page_edit_write_epoch::PAGE_EDIT_WRITES
        .sample()
        .completed_writes;
    while let Ok(command) = rx.recv() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        match command {
            SearchPrepareCommand::MetadataResources(current) => resources = current,
            SearchPrepareCommand::Everything(query, request_cancel) => {
                let query_started = Instant::now();
                let result = crate::everything_ipc::query(&query, &request_cancel);
                if cancel.load(Ordering::Relaxed) || request_cancel.is_cancelled() {
                    break;
                }
                match result {
                    Ok(reply) => {
                        crate::logger::log(format!(
                            "everything: query_ms={:.3} total={} raw={} actual_sort={}",
                            query_started.elapsed().as_secs_f64() * 1000.0,
                            reply.total_items,
                            reply.rows.len(),
                            reply.actual_sort
                        ));
                        let policy = crate::everything_results::EverythingPolicy::from_settings(
                            &sidecar_settings,
                        );
                        let classify_started = Instant::now();
                        let Some(dataset) = crate::everything_results::project_reply(
                            reply,
                            &policy,
                            &crate::io_semaphore::GlobalIoSemaphore::process_shared(
                                sidecar_settings.indexer_speed_profile.io_permits(),
                            ),
                            &request_cancel,
                            &cancel,
                        ) else {
                            break;
                        };
                        crate::logger::log(format!(
                            "everything: classify_ms={:.3} displayed={} unreadable={}",
                            classify_started.elapsed().as_secs_f64() * 1000.0,
                            dataset.rows.len(),
                            dataset.stats.unreadable
                        ));
                        let _ = tx.send(SearchPrepareOutput::EverythingData(dataset));
                    }
                    Err(error) => {
                        crate::logger::log(format!("everything IPC: {error}"));
                        let _ = tx.send(SearchPrepareOutput::EverythingFailed(
                            error.user_message().into(),
                        ));
                    }
                }
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
            SearchPrepareCommand::RatingWrites {
                updates,
                through_generation,
            } => {
                if through_generation < rating_session_generation {
                    continue;
                }
                rating_overlay.extend(updates);
                rating_session_generation = through_generation;
                for hit in &mut state.all_hits {
                    if let Some(stars) = rating_overlay.get(&hit_rating_key(&hit.path)) {
                        hit.stars = *stars;
                    }
                }
            }
            SearchPrepareCommand::Batch(sequence, mut hits) => {
                hits.retain(|hit| {
                    crate::global_search::search_hit_type_is_visible(
                        &state.visibility,
                        &hit.path,
                        hit.kind,
                    ) && hit
                        .path
                        .split_once(crate::search_norm::ZIP_ENTRY_SEP)
                        .is_none_or(|(container, member)| {
                            archive_visibility.allows_member(Path::new(container), member)
                        })
                });
                let rating_before = crate::rating_db::RATING_WRITES.sample();
                if let Ok(db) = crate::rating_db::RatingDb::open_readonly(
                    &crate::rating_db::RatingDb::db_path(),
                ) {
                    let keys = hits
                        .iter()
                        .map(|hit| hit_rating_key(&hit.path))
                        .collect::<Vec<_>>();
                    match db.get_many_complete(&keys, 0) {
                        Ok(facts) => {
                            for (hit, key) in hits.iter_mut().zip(&keys) {
                                hit.stars = facts.value_for_requested(key);
                            }
                        }
                        Err(error) => {
                            crate::logger::log(format!(
                                "search: complete batch rating read failed: {error}"
                            ));
                            let ratings = db.get_many(&keys);
                            for (hit, key) in hits.iter_mut().zip(&keys) {
                                if let Some(&stars) = ratings.get(key) {
                                    hit.stars = stars;
                                }
                            }
                        }
                    }
                }
                for hit in &mut hits {
                    if let Some(stars) = rating_overlay.get(&hit_rating_key(&hit.path)) {
                        hit.stars = *stars;
                    }
                }
                let rating_after = crate::rating_db::RATING_WRITES.sample();
                // A mixed batch remains canonical source data, but cannot claim valid facts.
                // View rereads the full candidate set before membership is prepared.
                rating_cache = None;
                for hit in &hits {
                    state.accumulate_hit(hit);
                }
                if tx
                    .send(SearchPrepareOutput::RatedBatch(
                        sequence,
                        hits,
                        SearchRatingProvenance {
                            stamp: if crate::page_edit_write_epoch::EditWriteEpoch::read_is_stable(
                                rating_before,
                                rating_after,
                            ) {
                                rating_after
                            } else {
                                rating_before
                            },
                            session_generation: rating_session_generation,
                        },
                    ))
                    .is_err()
                {
                    break;
                }
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
            SearchPrepareCommand::Mtime(result) => {
                if let Some(container) = state.containers.get_mut(&search_path_key(&result.path)) {
                    container.mtime = result.mtime;
                }
            }
            SearchPrepareCommand::View(wish) => {
                let view_started = Instant::now();
                state.sort_mode = wish.sort_mode;
                let rating_order_applies = matches!(
                    wish.order_request,
                    crate::rating_sort::ListingOrderRequest::Rating(_)
                ) && !matches!(wish.view, GlobalSearchView::Aggregated);
                if rating_session_generation != wish.rating_write_generation {
                    let _ = tx.send(SearchPrepareOutput::Retry(wish));
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                    continue;
                }
                let keys = match &wish.source {
                    SearchProjection::Metadata => search_rating_keys_for_view(&state, &wish.view),
                    SearchProjection::Everything { dataset, .. } => dataset
                        .rows
                        .iter()
                        .filter_map(|row| search_item_rating_key(&row.item))
                        .collect(),
                };
                let cache_valid =
                    rating_cache
                        .as_ref()
                        .is_some_and(|(stamp, cached_keys, _, _)| {
                            cached_keys == &keys && crate::rating_db::RATING_WRITES.accepts(*stamp)
                        });
                if !cache_valid {
                    let before = crate::rating_db::RATING_WRITES.sample();
                    if before.active_writers != 0 {
                        let _ = tx.send(SearchPrepareOutput::Retry(wish));
                        ctx.request_repaint_of(egui::ViewportId::ROOT);
                        continue;
                    }
                    let (values, complete) = match crate::rating_db::RatingDb::open_readonly(
                        &crate::rating_db::RatingDb::db_path(),
                    ) {
                        Ok(db) => match db.get_many_complete(&keys, rating_session_generation) {
                            Ok(facts) => (
                                facts
                                    .iter_requested_ratings()
                                    .map(|(key, stars)| (key.to_owned(), stars))
                                    .collect(),
                                true,
                            ),
                            Err(error) => {
                                crate::logger::log(format!(
                                    "search: complete rating read failed: {error}"
                                ));
                                let partial = db.get_many(&keys);
                                (
                                    keys.iter()
                                        .map(|key| {
                                            (key.clone(), partial.get(key).copied().unwrap_or(0))
                                        })
                                        .collect(),
                                    false,
                                )
                            }
                        },
                        Err(_) => (keys.iter().map(|key| (key.clone(), 0)).collect(), false),
                    };
                    let after = crate::rating_db::RATING_WRITES.sample();
                    if !crate::page_edit_write_epoch::EditWriteEpoch::read_is_stable(before, after)
                    {
                        let _ = tx.send(SearchPrepareOutput::Retry(wish));
                        ctx.request_repaint_of(egui::ViewportId::ROOT);
                        continue;
                    }
                    rating_cache = Some((after, keys, values, complete));
                }
                let (rating_stamp, _, read_values, complete) = rating_cache.as_ref().unwrap();
                let rating_provenance = SearchRatingProvenance {
                    stamp: *rating_stamp,
                    session_generation: rating_session_generation,
                };
                let mut rating_values = read_values.clone();
                for (key, stars) in &rating_overlay {
                    if let Some(value) = rating_values.get_mut(key) {
                        *value = *stars;
                    }
                }
                for hit in &mut state.all_hits {
                    hit.stars = rating_values[&hit_rating_key(&hit.path)];
                }
                let rating_sort_failed = rating_order_applies && !complete;
                let sort = wish.order_request.standard_fallback();
                let seed = match wish.order_request {
                    crate::rating_sort::ListingOrderRequest::Shuffle { seed } => seed,
                    _ => 0,
                };
                let (mut items, mut image_metas, drilled_counts, drill_branches) =
                    if let SearchProjection::Everything { dataset, .. } = &wish.source {
                        let (items, metas) = everything::project_dataset(
                            dataset,
                            sort,
                            &rating_values,
                            &wish.rating_filter,
                            &wish.rating_preview,
                            seed,
                        );
                        (items, metas, HashMap::new(), HashSet::new())
                    } else {
                        match &wish.view {
                            GlobalSearchView::Flat => {
                                let (items, metas) = build_flat_items_with_recipe(
                                    &state,
                                    sort,
                                    &wish.rating_filter,
                                    &wish.rating_preview,
                                    seed,
                                );
                                (items, metas, HashMap::new(), HashSet::new())
                            }
                            GlobalSearchView::Aggregated => {
                                let (items, metas) = build_aggregated_items_prepared(&state);
                                (items, metas, HashMap::new(), HashSet::new())
                            }
                            GlobalSearchView::DrilledInto {
                                current_path,
                                is_zip,
                                ..
                            } => {
                                let counts =
                                    compute_drilled_subfolder_counts(&state, current_path, *is_zip);
                                let (items, metas, branches) = build_drilled_items_with_recipe(
                                    &state,
                                    current_path,
                                    *is_zip,
                                    sort,
                                    &wish.rating_filter,
                                    &wish.rating_preview,
                                    seed,
                                );
                                (items, metas, counts, branches)
                            }
                        }
                    };
                if let crate::rating_sort::ListingOrderRequest::Rating(spec) = wish.order_request
                    && rating_order_applies
                    && !rating_sort_failed
                {
                    sort_search_items_by_rating_values(
                        &mut items,
                        &mut image_metas,
                        &wish.view,
                        spec,
                        &rating_values,
                    );
                }
                if let Some(survivors) = wish.survivor_order.as_ref() {
                    retain_search_survivor_order_and_append_candidates(
                        &mut items,
                        &mut image_metas,
                        survivors,
                    );
                }
                let ratings = Some((
                    items
                        .iter()
                        .enumerate()
                        .filter_map(|(idx, item)| {
                            let key = search_item_rating_key(item)?;
                            Some((idx, rating_values.get(&key).copied().unwrap_or(0)))
                        })
                        .collect(),
                    rating_session_generation,
                ));
                let hit_rating_values = Some(
                    state
                        .all_hits
                        .iter()
                        .map(|hit| (hit_rating_key(&hit.path), hit.stars))
                        .collect(),
                );
                let before = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample();
                if cache_completion != before.completed_writes {
                    snapshot = Default::default();
                    queried.clear();
                    cache_completion = before.completed_writes;
                }
                if before.active_writers != 0 {
                    let _ = tx.send(SearchPrepareOutput::Retry(wish));
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                    continue;
                }
                let mut new_items = Vec::new();
                for item in &items {
                    if let Some(key) = crate::edit_source::page_key_for_grid_item(item)
                        && queried.insert(key)
                    {
                        new_items.push(item.clone());
                    }
                }
                let loaded = crate::app::page_edit_snapshot::PageEditSnapshot::load_and_project(
                    &new_items, available, &cancel,
                );
                #[cfg(test)]
                if !new_items.is_empty() {
                    lookup_passes += 1;
                    looked_up_keys += new_items.len();
                }
                // The cumulative values cover every batch, so their order must be this list's.
                match loaded.and_then(|loaded| {
                    let order = crate::app::page_edit_snapshot::PageKeyOrder::from_items(&items)?;
                    Ok(loaded.map(|(new_snapshot, _)| (new_snapshot, order)))
                }) {
                    Ok(Some((new_snapshot, order))) => {
                        snapshot.merge_from(new_snapshot);
                        snapshot.order = Arc::new(order);
                    }
                    Ok(None) => break,
                    Err(error) => {
                        queried.clear();
                        snapshot = Default::default();
                        let _ = tx.send(SearchPrepareOutput::Failed(wish, error));
                        ctx.request_repaint_of(egui::ViewportId::ROOT);
                        continue;
                    }
                }
                let projection = snapshot.project_order();
                let after = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample();
                if let Some(page_edits) =
                    crate::app::page_edit_snapshot::PageEditSnapshot::stable_projection(
                        before,
                        after,
                        snapshot.clone(),
                        projection,
                    )
                {
                    let media_paths = items
                        .iter()
                        .filter_map(|item| match item {
                            GridItem::Video(path) | GridItem::Audio(path) => Some(path.clone()),
                            _ => None,
                        })
                        .collect::<Vec<_>>();
                    let Some(sidecars) =
                        crate::app::folder_scan::discover_aggregate_video_sidecars_while(
                            &sidecar_settings,
                            &media_paths,
                            64,
                            || !cancel.load(Ordering::Relaxed),
                        )
                    else {
                        break;
                    };
                    if sidecars.skipped_parents > 0 {
                        crate::logger::log(format!(
                            "search sidecar discovery capped: scanned={} skipped={}",
                            sidecars.scanned_parents, sidecars.skipped_parents
                        ));
                    }
                    for (parent, error) in &sidecars.scan_errors {
                        crate::logger::log(format!(
                            "search sidecar discovery failed {}: {error}",
                            parent.display()
                        ));
                    }
                    let video_thumb_overrides = sidecars.by_video_path;
                    cache_completion = after.completed_writes;
                    let page_identity_index = Arc::new(
                        crate::app::file_type_resume::PreparedPageIdentityIndex::prepare(
                            &items,
                            None,
                            wish.visibility.clone(),
                        ),
                    );
                    let thumbnail_init = resources.thumbnail_owner.prepare();
                    let folder_thumbnails = resources
                        .thumbnail_owner
                        .prepared_folder_resources(thumbnail_init.as_ref());
                    let metadata = match &wish.source {
                        SearchProjection::Metadata => SearchMetadataInstall::Existing,
                        SearchProjection::Everything { .. } => {
                            match everything::prepare_everything_metadata(
                                &items,
                                &image_metas,
                                &resources,
                                folder_thumbnails.as_ref(),
                                &cancel,
                                &wish.visibility,
                            ) {
                                Ok(metadata) => metadata,
                                Err(error) => {
                                    let _ = tx.send(SearchPrepareOutput::Failed(wish, error));
                                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                                    continue;
                                }
                            }
                        }
                    };
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    if matches!(wish.source, SearchProjection::Everything { .. }) {
                        crate::logger::log(format!(
                            "everything: prepare run={} context={:?} count={} elapsed_ms={:.3}",
                            wish.run_sequence,
                            wish.context,
                            items.len(),
                            view_started.elapsed().as_secs_f64() * 1000.0
                        ));
                    }
                    let _ = tx.send(SearchPrepareOutput::Ready(
                        wish,
                        SearchPreparedItems {
                            thumbnail_owner: resources.thumbnail_owner.clone(),
                            thumbnail_init,
                            metadata,
                            rating_provenance,
                            page_identity_index,
                            items,
                            image_metas,
                            video_thumb_overrides,
                            drilled_counts,
                            drill_branches,
                            page_edits,
                            ratings,
                            hit_rating_values,
                            rating_sort_failed,
                            #[cfg(test)]
                            lookup_passes,
                            #[cfg(test)]
                            looked_up_keys,
                        },
                    ));
                } else {
                    queried.clear();
                    snapshot = Default::default();
                    let _ = tx.send(SearchPrepareOutput::Retry(wish));
                }
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
        }
    }
}

impl App {
    /// Use the accepted row projection, never a fresh scan of unfiltered hits.
    /// Closing/cancelling ends that projection; rows retained during asynchronous
    /// restoration keep their existing physical-item open behavior.
    pub(crate) fn global_search_folder_is_branch(&self, path: &Path) -> bool {
        self.global_search.active
            && self.items_are_global_search_view
            && self.global_search.drill_branches.contains(path)
    }

    /// Ctrl+G 検索結果ビュー専用の軽量 items 差し替え (Codex P2 指摘対応)。
    ///
    /// `start_loading_items` がやるフォルダ切替フルコース (sidecar flush / fullscreen 閉じ /
    /// catalog open / prewarm_rating_cache / worker spawn / settings.last_folder 保存) は
    /// **実行しない**。この関数は以下の最小限を整合させるだけ:
    ///
    /// - items / thumbnails / image_metas を新しい並びに差し替え
    /// - 旧インデックスを参照していた requested / checked / pending_finalize / selected を解除
    /// - search_filter / search_query をクリア (Ctrl+F と共存させないため)
    /// - in-flight の search_pending / metadata_pending を cancel
    /// - visible_indices を再計算
    /// - スクロールを先頭に戻す
    ///
    /// catalog / folder_history / current_folder は触らない — Ctrl+G は `saved_folder` で
    /// 独自に戻り先を保持するため、実フォルダの概念は介入させない。
    #[cfg(test)]
    pub(crate) fn replace_search_view_items(
        &mut self,
        items: Vec<GridItem>,
        image_metas: Vec<Option<(i64, i64)>>,
    ) {
        self.replace_search_view_items_with_ratings(
            items,
            image_metas,
            None,
            false,
            None,
            SearchItemsRebuild::Ordinary,
            SearchMetadataInstall::Existing,
            HashSet::new(),
        );
    }

    fn replace_search_view_items_with_ratings(
        &mut self,
        items: Vec<GridItem>,
        image_metas: Vec<Option<(i64, i64)>>,
        prepared_ratings: Option<(HashMap<usize, u8>, u64)>,
        preserve_rating_details_order: bool,
        page_identity_index: Option<Arc<crate::app::file_type_resume::PreparedPageIdentityIndex>>,
        rebuild: SearchItemsRebuild,
        metadata: SearchMetadataInstall,
        drill_branches: HashSet<PathBuf>,
    ) {
        use std::sync::atomic::Ordering;
        debug_assert_eq!(items.len(), image_metas.len());
        self.end_page_edit_tools_before_items_adoption("search_items", &items);
        // Source rows can still be edited while the first search result is pending.
        self.save_departing_session_grid_positions();
        // 検索ビューに切り替えるのでネスト ZIP ツリーナビ状態を破棄する。
        // (zip_nav 維持の軽量経路 zip_nav_show_current_level は install_new_items を
        // 直接呼ぶのでここを通らない。)
        self.zip_nav = None;
        // ファイル名スタックも解除する。検索は start_loading_items を通らない軽量経路なので、
        // ここで意図 (stack_mode_requested) と実体 (stack_view) の両方を明示的に破棄しないと、
        // 検索を閉じて同一フォルダへ戻ったとき (folder_changes=false) にスタックモードが
        // 復活してしまう (Codex P2)。
        self.stack_mode_requested = false;
        self.stack_view = None;
        self.stack_return_state = None;
        self.stack_showing_flat = false;
        // 進行中のスタックスクリプトワーカーも明示破棄する。`poll_stack_script` の妥当性判定
        // (stack_mode_requested=false) でも次フレームに破棄されるが、他の解除経路
        // (start_loading_items / reset_to_drive_list / トグル) と挙動を揃え、ワーカーを
        // 1 フレーム余分に走らせない (= 結果適用の取りこぼしも防ぐ)。
        self.cancel_stack_script_pending();
        // 旧タスク停止: インデックスが付け替わるので in-flight は意味を失う
        if let Some(pending) = self.search_pending.take() {
            pending.cancel();
        }
        if let Some(pending) = self.metadata_pending.take() {
            pending.cancel();
        }
        // ストリーミング中に 1 秒毎の rebuild が来るので、同一パスの Loaded サムネを
        // 使い回してテクスチャ再アップロードによる画面ちらつきを防ぐ。
        // 旧 items + thumbnails から path-keyed map を作っておき、後で新位置に転送する。
        let preserved: HashMap<ThumbReuseKey, ThumbnailState> = self
            .items
            .iter()
            .zip(self.thumbnails.iter())
            .filter_map(|(it, st)| match st {
                ThumbnailState::Loaded { .. } => thumb_reuse_key(it).map(|k| (k, st.clone())),
                _ => None,
            })
            .collect();
        let preserved_thumb_pixels: HashMap<ThumbReuseKey, Arc<egui::ColorImage>> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, it)| {
                self.thumb_pixels
                    .get(&i)
                    .cloned()
                    .and_then(|pixels| thumb_reuse_key(it).map(|k| (k, pixels)))
            })
            .collect();
        let preserved_thumb_layers: HashMap<
            ThumbReuseKey,
            Arc<Vec<crate::edit_preview_cache::CachedAnnotationLayer>>,
        > = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, it)| {
                self.thumb_edit_preview_layers
                    .get(&i)
                    .cloned()
                    .and_then(|layers| thumb_reuse_key(it).map(|key| (key, layers)))
            })
            .collect();
        // 選択中アイテム + チェック済みアイテムの「内容キー」をスナップショット。
        // ストリーミング rebuild で items 並びが変わってもカーソル位置とチェック状態を
        // 同じ内容のセルに追従させる (idx ベースだと別アイテムを指す事故になる)。
        let selected_key = self
            .selected
            .and_then(|i| self.items.get(i))
            .and_then(thumb_reuse_key);
        let anchor_key = self
            .grid_click_selection_anchor
            .and_then(|anchor| anchor.index_for_generation(self.items_generation))
            .and_then(|i| self.items.get(i))
            .and_then(thumb_reuse_key);
        let checked_keys: HashSet<ThumbReuseKey> = self
            .checked
            .iter()
            .filter_map(|&i| self.items.get(i).and_then(thumb_reuse_key))
            .collect();
        let detail_keys = (preserve_rating_details_order
            && self.settings.grid_view_mode == crate::settings::GridViewMode::Details
            && self.settings.details_sort_key == crate::settings::DetailsSortKey::Rating)
            .then(|| {
                self.details_order
                    .iter()
                    .filter_map(|&index| self.items.get(index).map(GridItem::perf_key))
                    .collect::<Vec<_>>()
            });
        // PDF render pool に残っている旧 search 結果の render ジョブを stale prune
        // する。`bump_render_epoch_only` は cancel_token / catchup を touch しないので、
        // worker 再 spawn なしの replace 経路で worker を殺さない。
        // (docs/pdf-pool-context-epoch-plan.md Phase 4)
        self.bump_render_epoch_only();
        // items_generation bump + thumbnails 初期化を一箇所に集約。
        // これ以降に届く旧ワーカーの ThumbMsg は poll_thumbnails の
        // 世代不一致チェックで破棄される。
        let recipe = crate::app::book_materialization::ProjectionRecipe::ExtractedResult(
            crate::app::book_materialization::ExtractedSurface::Search(
                crate::app::top_level_grid_view::TopLevelSearchView::Global,
            ),
        );
        let (prepared_tags, video_pins) = match metadata {
            SearchMetadataInstall::Existing => {
                self.install_new_items(items, image_metas);
                (None, SearchVideoPins::Existing)
            }
            SearchMetadataInstall::Prepared(prepared) => {
                self.install_prepared_aggregate_items(
                    recipe.clone(),
                    items,
                    image_metas,
                    page_identity_index
                        .as_ref()
                        .expect("prepared Search identity")
                        .clone(),
                );
                self.folder_pin_map = prepared.pins;
                self.converted_archive_cache_paths = prepared.converted;
                self.catch_up_converted_archive_sources();
                (
                    Some(prepared.tags),
                    SearchVideoPins::Prepared(prepared.video_pin_blobs),
                )
            }
        };
        self.projection_recipe = recipe;
        if let Some(index) = page_identity_index {
            let previous = std::mem::replace(&mut self.page_identity_index, index);
            self.retire_smart_folder_payloads([
                Box::new(previous) as crate::app::smart_folder::RetiredSmartFolderPayload
            ]);
        } else {
            self.prepare_current_listing_page_identity_index(
                self.global_search.visibility.clone(),
                None,
            );
        }
        // install_new_items は既定で false に倒すので、合成ビューであることを上書き。
        // rating 変更時の rebuild_items_from_global_search 判定で参照される (Codex P2)。
        self.items_are_global_search_view = true;
        self.global_search.drill_branches = drill_branches;
        // idx ベース状態 + キュー排水 (requested / pending_finalize / texture_backlog /
        // keep_* / rotation / rating / adjustment_cache / thumb_pixels / ai_* / fs_* /
        // reload_queue / heavy_io_queue / tag_prewarm_*) を一括破棄。
        // (`self.checked` も中で clear される。下で content-key から復元)
        self.invalidate_idx_state_and_queues();
        if let Some((cache, generation)) = prepared_ratings {
            self.rating_cache = cache;
            self.overlay_rating_session_writes_since(generation);
        }
        // 旧 thumbnails を新位置にマージ。Loaded のままなら upload backlog に乗らず、
        // 同一フレームで前回のテクスチャがそのまま見え続けるのでちらつかない。
        // 補正用 source pixels も同じ content-key で移し、補正済み tex は再生成させる。
        // 同時に選択 / チェックも content-key で新 idx に再マップする。
        let mut restored_selected: Option<usize> = None;
        let mut restored_anchor: Option<usize> = None;
        if !preserved.is_empty()
            || selected_key.is_some()
            || anchor_key.is_some()
            || !checked_keys.is_empty()
        {
            for (i, item) in self.items.iter().enumerate() {
                let Some(key) = thumb_reuse_key(item) else {
                    continue;
                };
                if let Some(state) = preserved.get(&key) {
                    self.thumbnails[i] = state.clone();
                    if is_thumb_adjust_target(Some(item)) {
                        if let Some(pixels) = preserved_thumb_pixels.get(&key) {
                            self.thumb_pixels.insert(i, Arc::clone(pixels));
                        }
                        if let Some(layers) = preserved_thumb_layers.get(&key) {
                            self.thumb_edit_preview_layers.insert(i, Arc::clone(layers));
                        }
                    }
                }
                if selected_key.as_ref() == Some(&key) {
                    restored_selected = Some(i);
                }
                if anchor_key.as_ref() == Some(&key) {
                    restored_anchor = Some(i);
                }
                if checked_keys.contains(&key) {
                    self.checked.insert(i);
                }
            }
        }
        self.selected = restored_selected;
        self.grid_click_selection_anchor = restored_anchor
            .map(|index| crate::app::GridClickSelectionAnchor::new(index, self.items_generation));
        // 番号付きのページ編集は install_new_items の共通入口で入れ替え済み。
        // generation / cache はページ編集状態ではないが、idx 入れ替えで stale になるので併せて落とす。
        self.local_adjust_generation.clear();
        self.local_adjust_cache.clear();
        // path-keyed キャッシュも Ctrl+G では items が総入れ替わりするのでリセット。
        self.metadata_cache.clear();
        self.caption_display.clear();
        self.auto_tag_display.clear();
        self.exif_cache.clear();
        self.xmp_cache.clear();
        self.clear_tags_cache();
        // Ctrl+F フィルタの残留を解除 (Ctrl+G と共存させない)
        self.search_filter = None;
        self.clear_search_draft_on_end(crate::ui_pinned_search::PinnedSearchKind::Local);
        // 選択を復元できたときは scroll_to_selected を立てて view を追従させる。
        // 復元できなかった (= 旧選択アイテムが消えた / 初回 install) ときは従来通り
        // 先頭にスクロール。
        if restored_selected.is_some() {
            self.grid_scroll.set_reveal_requested(true);
        } else {
            self.grid_scroll.set_position(0.0);
            self.grid_scroll.set_reveal_requested(false);
        }
        self.scroll_hint.store(0, Ordering::Relaxed);
        if let Some(keys) = detail_keys.as_ref() {
            let positions = self
                .items
                .iter()
                .enumerate()
                .map(|(index, item)| (item.perf_key(), index))
                .collect::<HashMap<_, _>>();
            self.details_order = keys
                .iter()
                .filter_map(|key| positions.get(key).copied())
                .collect();
        }
        match rebuild {
            SearchItemsRebuild::DeferredRatingMembership => {}
            SearchItemsRebuild::Ordinary if detail_keys.is_some() => {
                self.rebuild_visible_indices_after_rating_publication()
            }
            SearchItemsRebuild::Ordinary => self.rebuild_visible_indices(),
        }
        // auto_aspect: invalidate で samples を全クリアしたが、Ctrl+G では preserved
        // で thumbnails が新 idx に復元されている。Auto モードならそれらから samples を
        // 再構築 (Codex P3 2026-05)。
        if self.settings.thumb_aspect_auto {
            self.rebuild_auto_aspect_samples_from_loaded();
            self.maybe_apply_auto_aspect(false);
        }
        // tag_prewarm worker は invalidate_idx_state_and_queues で cancel されているので、
        // 検索結果向けに再起動 + fts_meta から tags_cache を再プリウォーム。
        {
            let _section =
                crate::perf::stall::PollSection::start(crate::perf::stall::PollPart::TagPrewarm);
            if let Some(tags) = prepared_tags {
                self.replace_tags_cache(tags);
                if self.settings.write_rating_to_xmp {
                    self.tag_prewarm_pending = Some(crate::tag_prewarm::spawn());
                }
            } else {
                self.prewarm_grid_tags();
            }
        }
        // Ctrl+G 結果の動画サムネ抽出スレッドを (必要に応じて) 再 spawn する。
        // streaming 中は pin 持ち動画のみ、`done=true` 後は全動画を Shell API で展開する。
        self.respawn_search_video_thread(video_pins);
    }

    /// Ctrl+G 結果ビュー専用の動画サムネ抽出スレッドの候補リストを組み立てる。
    /// 単体テスト容易性のため `respawn_search_video_thread` から切り出した純粋関数。
    ///
    /// - `Loaded` 状態の動画は除外 (= preserve 経路で既にテクスチャを持つ)
    /// - `streaming=true` (= `global_search.done == false`) のときは `pin_paths` に
    ///   含まれる動画だけを残す。これは「streaming 中は Shell API の重い処理を避け、
    ///   `video_pins` DB から WebP を取り出すだけで完結する動画だけサムネ表示する」
    ///   設計に対応 (詳細は `respawn_search_video_thread` の doc を参照)。
    /// - `streaming=false` のときは全 not-Loaded 動画を返す。
    pub(crate) fn compute_search_video_candidates(
        items: &[GridItem],
        thumbnails: &[ThumbnailState],
        pin_paths: &HashSet<std::path::PathBuf>,
        streaming: bool,
    ) -> Vec<(usize, std::path::PathBuf, u64)> {
        debug_assert_eq!(items.len(), thumbnails.len());
        items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| match item {
                GridItem::Video(p) => {
                    if matches!(thumbnails.get(i), Some(ThumbnailState::Loaded { .. })) {
                        return None;
                    }
                    if streaming && !pin_paths.contains(p) {
                        return None;
                    }
                    // file_size は検索結果ビューでは取得していないので 0 を渡す。
                    Some((i, p.clone(), 0_u64))
                }
                _ => None,
            })
            .collect()
    }

    /// Ctrl+G 結果ビュー専用の動画サムネ抽出スレッドを再 spawn する。
    ///
    /// 通常閲覧 / Ctrl+S と異なり、Ctrl+G の `replace_search_view_items` は
    /// `start_loading_items` を経由しないため `spawn_video_thread` が呼ばれない。
    /// 結果として `GridItem::Video` は `ThumbnailState::Pending` のまま放置される。
    /// このヘルパが補う。
    ///
    /// ## 設計上の妥協 (docs/search-architecture.md と Codex review 反映)
    ///
    /// 1. **`items_generation` バンプとの両立**:
    ///    streaming 中は `replace_search_view_items` が ~1 秒ごとに走り、毎回
    ///    `items_generation` が bump する。spawn 時に snapshot された items_gen で
    ///    ThumbMsg を送るので、次の bump で前回の spawn の結果は破棄される。
    ///    対策として: streaming 中 (`global_search.done == false`) は **pin 持ち
    ///    動画だけを spawn 対象**にする。pin 経路は WebP デコードのみで Shell API を
    ///    呼ばないので 1 spawn が ~100ms 未満で完結し、cancel + 再 spawn による
    ///    重複処理コストが小さい。
    ///    `done=true` (= streaming 終了 / view 切替後の安定状態) では Shell API を
    ///    含む通常チェーンを起動。items_gen はその時点で安定しているためメッセージは
    ///    破棄されない。
    ///
    /// 2. **同名 stem の sidecar 画像 leak 回避**:
    ///    The accepted prepared-list worker supplies a full-path source map shared by video/audio.
    ///    Only that generation's map is passed; identical stems in unrelated parents cannot leak.
    ///
    /// 3. **重複 Shell 呼び出し抑制**:
    ///    既存の per-search cancel (`search_video_thread_cancel`) を毎回上書きする
    ///    ことで、前 spawn を素早く終了させる。spawn_video_thread の cancel チェックは
    ///    Shell call の合間に入るので 1 件分のラグはあるが、Shell Thumbcache が hit
    ///    する 2 回目以降は ms オーダーで完了する。Codex P2 #3 指摘の緩和策。
    fn respawn_search_video_thread(&mut self, video_pins: SearchVideoPins) {
        use std::sync::atomic::Ordering;
        // 旧 spawn を cancel する (worker は次の Shell call 終了後に exit)。
        if let Some(old) = self.search_video_thread_cancel.take() {
            old.store(true, Ordering::Relaxed);
        }
        // 検索結果ビュー以外では何もしない (通常閲覧 / Ctrl+S は start_loading_items が
        // spawn_video_thread を別経路で呼ぶ)。
        if !self.items_are_global_search_view {
            return;
        }
        // 診断ログ (Codex 2026-05-25): respawn が呼ばれたか / Aggregated 等で Video が
        // 1 つも無いか / candidates の内訳がわかるよう、items 内の Video 件数を記録。
        // Aggregated view では items は `GridItem::SearchContainer` になり、
        // `GridItem::Video` が 0 件で「pin 持ち動画だけ出る」現象は起きないはずだが、
        // 万一 view 違いだと早期 return 経路が変わるので追跡できるようにする。
        let view_label = match self.global_search.view() {
            GlobalSearchView::Flat => "Flat",
            GlobalSearchView::Aggregated => "Aggregated",
            GlobalSearchView::DrilledInto { .. } => "DrilledInto",
        };
        let total_videos_in_items = self
            .items
            .iter()
            .filter(|it| matches!(it, GridItem::Video(_)))
            .count();
        // まず not-Loaded 動画 path を全部集めて pin lookup を 1 度で済ませる
        // (Codex P2 #4: not-Loaded 集合に限定して video_pin_db を叩く)。
        let not_loaded_paths: Vec<std::path::PathBuf> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| match item {
                GridItem::Video(p)
                    if !matches!(self.thumbnails.get(i), Some(ThumbnailState::Loaded { .. })) =>
                {
                    Some(p.clone())
                }
                _ => None,
            })
            .collect();
        if not_loaded_paths.is_empty() {
            crate::logger::log(format!(
                "[search video] respawn skip: view={view_label} done={} total_videos={total_videos_in_items} not_loaded=0",
                self.global_search.done,
            ));
            return;
        }
        let pin_blobs = match video_pins {
            // Completed Everything payload: no DB open, SQL, BLOB copy, or fallback.
            SearchVideoPins::Prepared(blobs) => blobs,
            // Existing Ctrl+G synchronous lookup is reported separately. Its
            // streaming/pin-only policy is outside this bounded Everything fix.
            SearchVideoPins::Existing => {
                let _section = crate::perf::stall::PollSection::start(
                    crate::perf::stall::PollPart::VideoPinFetch,
                );
                Arc::new(
                    self.video_pin_db
                        .as_ref()
                        .map_or_else(HashMap::new, |db| db.lookup_webps_many(&not_loaded_paths)),
                )
            }
        };
        let pin_paths: HashSet<std::path::PathBuf> = pin_blobs.keys().cloned().collect();
        let streaming = !self.global_search.done;
        let candidates = Self::compute_search_video_candidates(
            &self.items,
            &self.thumbnails,
            &pin_paths,
            streaming,
        );
        let candidates_pin_count = candidates
            .iter()
            .filter(|(_, p, _)| pin_paths.contains(p))
            .count();
        let candidates_shell_count = candidates.len() - candidates_pin_count;
        crate::logger::log(format!(
            "[search video] respawn: view={view_label} done={} streaming={streaming} \
             total_videos={total_videos_in_items} not_loaded={} pins={} \
             candidates={} (pin={candidates_pin_count} shell={candidates_shell_count})",
            self.global_search.done,
            not_loaded_paths.len(),
            pin_paths.len(),
            candidates.len(),
        ));
        if candidates.is_empty() {
            return;
        }
        // 新 cancel を作成して保存。
        let new_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.search_video_thread_cancel = Some(std::sync::Arc::clone(&new_cancel));
        // Full paths come from this accepted search-list preparation, not the previous physical folder.
        self.spawn_video_thread(
            self.tx.clone(),
            new_cancel,
            candidates,
            self.video_thumb_overrides.clone(),
            pin_blobs,
        );
    }

    /// Ctrl+G opens the input; repeating it preserves the search session.
    pub(crate) fn toggle_global_search(&mut self) {
        self.open_global_search();
    }

    pub(crate) fn open_global_search(&mut self) {
        if self.edit_owner(crate::ui_pinned_search::PinnedSearchKind::Metadata) {
            self.global_search.focus_request = true;
            return;
        }
        if self.global_search.active {
            self.switch_search_source(SearchSource::Metadata);
            return;
        }
        let fallback_origin = self.current_folder.clone();
        let transferred_origin = self.take_origin_for_search_entry(crate::app::SearchMode::Global);
        self.global_search.active = true;
        self.global_search.source = SearchSource::Metadata;
        self.global_search.input_quiet = None;
        // A retained draft is idle until edited/submitted. Empty legacy sessions
        // keep their existing initial state; neither case publishes applied conditions.
        if !self.global_search.metadata_draft.is_empty() {
            self.global_search.done = true;
        }
        self.global_search.focus_request = true;
        if let Some(origin) = transferred_origin {
            self.global_search.saved_folder = origin.restore.legacy_path().or(fallback_origin);
            self.global_search_subfolder_restore = origin.restore.subfolder_restore().map(Box::new);
        } else {
            self.global_search.saved_folder = fallback_origin;
            self.global_search_subfolder_restore = None;
        }
        // Ctrl+G 中は current_folder_rating() が 0 を返す規約なので、
        // 旧フォルダの★が残っているとアドレスバーにちらつく。
        self.container_rating_state = crate::app::container_rating::ContainerRatingState::Empty;
        // 防御的: 前回 Ctrl+G セッションの cancel が残っていれば落とす
        // (close_global_search で必ずクリアされる想定だが念のため)。
        if let Some(old) = self.search_video_thread_cancel.take() {
            old.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    pub(crate) fn close_global_search(&mut self) {
        if !self.global_search.active {
            return;
        }
        if let Some(crate::app::top_level_grid_view::TopLevelGridRestore::SmartFolder(state)) =
            self.top_level_grid_view.return_to().cloned()
            && self.begin_smart_search_return_navigation(state)
        {
            return;
        }
        let return_origin = self.dismiss_global_search_with_origin();
        self.restore_view_return_origin(return_origin);
    }

    /// Ctrl+G を終了して戻り先だけを引き渡す。スマートフォルダ等へ直行する場合に、
    /// 元の合成ビューを一度prepareして直後にcancelする競合を避ける。
    pub(crate) fn global_search_return_context_without_restore(
        &self,
        canonical_return_to: Option<&crate::app::top_level_grid_view::TopLevelGridRestore>,
    ) -> crate::app::top_level_grid_view::TopLevelGridRestore {
        self.view_return_context_from_canonical_or_fallback(
            canonical_return_to.map(std::borrow::Cow::Borrowed),
            || {
                let path = self.global_search.saved_folder.clone();
                let subfolder_restore = self
                    .global_search_subfolder_restore
                    .as_deref()
                    .cloned()
                    .or_else(|| {
                        self.subfolder_expansion_restore_for_synthetic_path(path.as_deref())
                    });
                (path, subfolder_restore)
            },
        )
    }

    pub(crate) fn dismiss_global_search_without_restore(
        &mut self,
    ) -> crate::app::top_level_grid_view::TopLevelGridRestore {
        self.dismiss_global_search_with_origin().restore
    }

    pub(crate) fn dismiss_global_search_with_origin(
        &mut self,
    ) -> crate::app::top_level_grid_view::TopLevelGridOrigin {
        self.cancel_pending_folder_nav();
        // pending があれば SearchHandle の Drop impl で cancel される
        self.global_search.pending = None;
        self.retire_search_prepare();
        self.retire_search_accepted();
        self.global_search.source = SearchSource::Metadata;
        // Ctrl+G 結果の動画サムネ抽出スレッドを cancel。後続の load_folder で
        // cancel_token 自体も bump されるが、こちらは Shell call 中の worker に
        // 早めに「やめてよい」を伝える専用フラグ。
        if let Some(old) = self.search_video_thread_cancel.take() {
            old.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        // **Codex P3-1 対応**: container mtime worker も同様に drop して cancel する。
        // 検索ビューを抜けたあとに SMB 越しの fs::metadata が裏で走り続けるのを止める。
        self.global_search.mtime_lookup_pending = None;
        self.global_search.active = false;
        self.global_search.input_quiet = None;
        self.global_search.has_focus = false;
        // Ctrl+G 中に 0 で埋めたキャッシュを破棄して、復帰先フォルダの実値を再計算させる。
        self.container_rating_state = crate::app::container_rating::ContainerRatingState::Empty;
        // Codex round-9 Should-fix #2: drill state / all_hits / done フラグも明示クリア。
        // 旧実装は containers だけクリアしていたため、DrilledInto のまま閉じて再度 Ctrl+G を
        // 開くと、検索前なのに戻るボタンや古い drill-down UI が残る可能性があった。
        self.global_search.containers.clear();
        self.global_search.all_hits.clear();
        self.global_search.clear_projection_branches();
        self.global_search.drill = None;
        self.global_search.aggregate = false;
        self.global_search.aggregate_auto = true;
        self.clear_search_draft_on_end(crate::ui_pinned_search::PinnedSearchKind::Metadata);
        self.clear_search_draft_on_end(crate::ui_pinned_search::PinnedSearchKind::Everything);
        self.global_search.last_executed.clear();
        self.global_search.metadata_run = MetadataAppliedSpec::default();
        self.global_search.reject_message = None;
        self.global_search.tag_bridge_suggestions.clear();
        self.global_search.done = false;
        self.global_search.truncated = false;
        self.global_search.total_valid = 0;
        self.global_search.total_scanned = 0;
        self.items_are_global_search_view = false;
        // Ctrl+G 専用のサブフォルダ件数キャッシュも破棄する。folder_rating_match が
        // 旧データを誤って返さないように、saved_folder への load_folder より先に消す。
        self.search_drilled_folder_counts.clear();
        let path = self.global_search.saved_folder.take();
        let subfolder_restore = self
            .global_search_subfolder_restore
            .take()
            .map(|state| *state)
            .or_else(|| self.take_subfolder_expansion_restore_for_synthetic_path(path.as_deref()));
        let canonical = self.top_level_grid_view.take_return_origin();
        let route = canonical
            .as_ref()
            .map(|origin| origin.route.clone())
            .unwrap_or_default();
        let restore = self.view_return_context_from_canonical_or_fallback(
            canonical.map(|origin| std::borrow::Cow::Owned(origin.restore)),
            || (path, subfolder_restore),
        );
        crate::app::top_level_grid_view::TopLevelGridOrigin { restore, route }
    }

    /// Poll after this pass's edits; composition blocks and restarts the quiet period.
    pub(crate) fn poll_global_search_debounce(&mut self, ctx: &egui::Context) {
        use crate::search_input_quiet::SearchInputQuietPoll;
        if !self.global_search.active
            || self.global_search.source != SearchSource::Metadata
            || self.tag_view_edit_waits_for_submit()
        {
            self.global_search.input_quiet = None;
            return;
        }
        let composing = crate::ime_focus::ime_composition_unfinished(ctx);
        let Some(reservation) = self.global_search.input_quiet.as_mut() else {
            return;
        };
        match reservation.poll(Duration::from_secs_f64(ctx.input(|i| i.time)), composing) {
            SearchInputQuietPoll::Wait(remaining) => ctx.request_repaint_after(remaining),
            SearchInputQuietPoll::Composing => {}
            SearchInputQuietPoll::Ready => {
                let _section = crate::perf::stall::PollSection::start(
                    crate::perf::stall::PollPart::SearchDebounce,
                );
                self.spawn_global_search(ctx);
            }
        }
    }

    /// An explicit submit bypasses the quiet period and prepares exactly one run.
    pub(crate) fn submit_global_search(&mut self, ctx: &egui::Context) {
        if !self.indexer_init.is_terminal() {
            self.reserve_global_search_until_ready(ctx, true);
            return;
        }
        self.global_search.input_quiet = None;
        self.spawn_global_search(ctx);
    }

    fn reserve_global_search_until_ready(&mut self, ctx: &egui::Context, submit: bool) {
        // An unaccepted request keeps its elapsed reservation. Enter makes it due
        // immediately; the common viewer rule may still discard that reservation.
        if submit || self.global_search.input_quiet.is_none() {
            self.global_search.input_quiet = Some(
                crate::search_input_quiet::SearchInputQuietReservation::Waiting {
                    deadline: Duration::from_secs_f64(ctx.input(|i| i.time)),
                },
            );
        }
        self.global_search.reject_message = Some("検索の準備中".to_string());
    }

    fn restart_search_page_edit_prepare(&mut self, ctx: &egui::Context) -> bool {
        self.retire_search_prepare();
        match SearchPageEditPrepare::spawn(
            ctx,
            crate::app::page_edit_snapshot::PageEditAvailability::for_app(self),
            self.settings.file_type_visibility.clone(),
            self.settings.thumbnail_source_discovery_snapshot(),
            SearchMetadataResources::for_app(self),
        ) {
            Ok(prepare) => self.global_search.page_edit_prepare = Some(prepare),
            Err(error) => {
                self.global_search.reject_message = Some(error);
                self.global_search.done = true;
                return false;
            }
        }
        true
    }

    /// 現在のクエリで検索を spawn する。
    pub(crate) fn spawn_global_search(&mut self, ctx: &egui::Context) {
        self.spawn_global_search_with_refresh(ctx, false);
    }

    pub(crate) fn refresh_global_search(&mut self, ctx: &egui::Context) {
        self.spawn_global_search_with_refresh(ctx, true);
    }

    /// Automatic updates refresh the accepted conditions without submitting the draft.
    pub(crate) fn refresh_executed_global_search(&mut self, ctx: &egui::Context) {
        if let Some(dataset) = self.everything_dataset_for_reprojection() {
            self.request_everything_view_build_with_survivors(dataset, None);
            return;
        }
        if self.global_search.source != SearchSource::Metadata
            || matches!(
                self.global_search.accepted,
                SearchAccepted::Everything { .. }
            )
            || self.global_search.metadata_run.query.trim().is_empty()
            || !self.indexer_init.is_terminal()
        {
            return;
        }
        let draft = std::mem::replace(
            &mut self.global_search.metadata_draft,
            self.global_search.metadata_run.query.clone(),
        );
        let filters = std::mem::replace(
            &mut self.global_search.filters,
            self.global_search.metadata_run.filters.clone(),
        );
        let reservation = self.global_search.input_quiet.take();
        self.spawn_global_search_with_refresh(ctx, true);
        self.global_search.metadata_draft = draft;
        self.global_search.filters = filters;
        self.global_search.input_quiet = reservation;
    }

    fn spawn_global_search_with_refresh(&mut self, ctx: &egui::Context, refresh: bool) {
        // Indexerのreadinessとは独立した、保存設定だけのフィルター健全化。
        // 準備中も削除済み/対象外のfavoriteを解除し、表示と検索scopeを一致させる。
        let ownership = crate::metadata_ownership::metadata_ownership(
            &self.settings.favorites,
            &[self.settings.books_root_path()],
        );
        let favs = resolve_favorite_filter(
            &mut self.global_search.filters.favorite,
            &self.settings.favorites,
            &ownership,
        );
        if !self.indexer_init.is_terminal() {
            self.reserve_global_search_until_ready(ctx, false);
            return;
        }
        self.global_search.input_quiet = None;
        if !refresh || self.global_search.metadata_draft != self.global_search.last_executed {
            self.retire_main_list_requests_for_surface_switch();
        }
        if !refresh {
            self.move_grid_cursor(None, crate::app::GridCursorIntent::Automatic);
            self.grid_scroll.set_position(0.0);
        }
        self.retire_search_accepted();
        if refresh {
            self.global_search.reset_for_refresh();
        } else {
            self.global_search.reset_for_new_query();
        }
        self.global_search.metadata_run = MetadataAppliedSpec {
            query: self.global_search.metadata_draft.clone(),
            filters: self.global_search.filters.clone(),
        };
        self.global_search.last_executed = self.global_search.metadata_run.query.clone();
        self.global_search.visibility = self.settings.file_type_visibility.clone();
        if !self.restart_search_page_edit_prepare(ctx) {
            return;
        }
        if self.global_search.metadata_run.query.trim().is_empty() {
            self.global_search.done = true;
            self.rebuild_items_from_global_search();
            return;
        }
        if let Some(db) = self.tags_db.as_ref() {
            self.global_search.tag_bridge_suggestions = tag_bridge_suggestions_for_query(
                db,
                &self.global_search.metadata_run.query,
                GLOBAL_SEARCH_TAG_BRIDGE_LIMIT,
            );
        }

        let Some(mgr) = self.indexer_init.as_ref() else {
            self.global_search.reject_message =
                Some("全文検索インデクサが利用できません".to_string());
            self.global_search.done = true;
            self.rebuild_items_from_global_search();
            return;
        };

        let scope = crate::global_search::SearchScope {
            kinds: search_scope_kinds(self.global_search.metadata_run.filters.kind),
            target: self.global_search.metadata_run.filters.target.clone(),
            mode: self.global_search.metadata_run.filters.or_mode.into(),
            ignore_epub: self.settings.epub_file_handling_ignores_epub(),
            ignore_archives: self.settings.archive_file_handling_ignores_convertible(),
            visibility: self.global_search.visibility.clone(),
        };

        let repaint_ctx = ctx.clone();
        let wake: crate::global_search::SearchWake = Arc::new(move || {
            // Ctrl+G の owner は main/root grid。worker 完了時に別 viewport の pass が
            // 進行中でも、current viewport ではなく ROOT を明示して起こす。
            repaint_ctx.request_repaint_of(egui::ViewportId::ROOT);
        });
        let handle = mgr.spawn_search(
            self.global_search.metadata_run.query.clone(),
            favs,
            scope,
            Some(wake),
        );
        self.global_search.pending = Some(SearchProducer::Metadata(handle));
        #[cfg(test)]
        crate::ime_focus::typing_probe::job(
            "metadata",
            &self.global_search.last_executed,
            crate::ime_focus::typing_probe::Outcome::Started,
        );
        #[cfg(test)]
        if crate::ime_focus::typing_probe::take_hold_metadata_ready() {
            self.hold_next_search_ready_for_test();
        }
        // items を空にして "検索中" 表示に切り替え
        self.rebuild_items_from_global_search();
    }

    /// `ensure_container_mtime_populated` が worker thread に投げた mtime 取得結果を
    /// try_recv で drain する (review #9 対応、毎フレーム呼ぶ)。worker 完了時に
    /// `rebuild_items_from_global_search` を 1 度走らせて新しい mtime で並び替える。
    pub(crate) fn poll_container_mtime_pending(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.global_search.mtime_lookup_pending.as_ref() else {
            return;
        };
        let mut applied = 0usize;
        let mut disconnected = false;
        loop {
            match pending.rx.try_recv() {
                Ok(result) => {
                    if let Some(prepare) = self.global_search.page_edit_prepare.as_ref() {
                        let _ = prepare.tx.send(SearchPrepareCommand::Mtime(result.clone()));
                    }
                    if let Some(container) = self
                        .global_search
                        .containers
                        .get_mut(&search_path_key(&result.path))
                    {
                        if container.mtime.is_none() {
                            container.mtime = result.mtime;
                            applied += 1;
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if disconnected {
            self.global_search.mtime_lookup_pending = None;
            // 全件 drain 完了。新しい mtime でソートし直すために 1 度 rebuild。
            self.rebuild_items_from_global_search();
        } else if applied > 0 {
            // pending 継続中はアイドル寝防止のため次フレームも poll させる。
            ctx.request_repaint();
        } else {
            ctx.request_repaint();
        }
    }

    /// SearchStreamEvent を try_recv で処理する (毎フレーム呼ぶ)。
    pub(crate) fn poll_global_search_events(&mut self, ctx: &egui::Context) {
        self.poll_search_page_edit_prepare(ctx);
        if self.global_search.done {
            return;
        }
        // 検索結果への操作 (セル選択 / スクロール) を検出したら自動ビュー切替を止める
        // (§4.3.2 (b))。閾値による自動切替はストリーミング中しか起きないので、done 後に
        // early return する本関数の冒頭で 1 箇所だけ判定すれば足りる。
        if self.global_search.aggregate_auto
            && self.global_search.drill.is_none()
            && (self.selected.is_some() || self.grid_scroll.offset() > 0.5)
        {
            self.global_search.aggregate_auto = false;
        }
        // rx を clone してから global_search の他フィールドを可変借用可能にする
        // (crossbeam-channel の Receiver は Clone 可能)
        let rx = match self.global_search.pending.as_ref() {
            Some(SearchProducer::Metadata(h)) => h.rx.clone(),
            _ => {
                self.poll_search_page_edit_prepare(ctx);
                return;
            }
        };
        let mut events_processed = 0;
        let mut changed = false;
        let mut stats_changed = false;
        let mut search_perf_section = None;
        while events_processed < MAX_EVENTS_PER_FRAME {
            let event = rx.try_recv();
            if !matches!(event, Err(crossbeam_channel::TryRecvError::Empty)) {
                crate::perf::stall::PollSection::ensure(
                    &mut search_perf_section,
                    crate::perf::stall::PollPart::SearchEvents,
                );
            }
            match event {
                Ok(SearchStreamEvent::Batch {
                    hits,
                    scanned_candidates,
                    valid_hits,
                    visibility_notice,
                }) => {
                    if let Some(notice) = visibility_notice {
                        self.show_feedback_warning(notice.message().into());
                    }
                    // Accepted batches enter the worker FIFO in order. The worker does
                    // the rating lookup before returning each rated batch to this owner.
                    if let Some(prepare) = self.global_search.page_edit_prepare.as_mut() {
                        prepare.raw_batch_sequence = prepare.raw_batch_sequence.wrapping_add(1);
                        let _ = prepare.tx.send(SearchPrepareCommand::Batch(
                            prepare.raw_batch_sequence,
                            hits,
                        ));
                    }
                    self.global_search.total_scanned = scanned_candidates;
                    self.global_search.total_valid = valid_hits;
                    stats_changed = true;
                    events_processed += 1;
                }
                Ok(SearchStreamEvent::Done { truncated, reason }) => {
                    self.global_search.done = true;
                    self.global_search.truncated = truncated;
                    match reason {
                        DoneReason::RejectedQuery(r) => {
                            #[cfg(test)]
                            crate::ime_focus::typing_probe::job(
                                "metadata",
                                &self.global_search.last_executed,
                                crate::ime_focus::typing_probe::Outcome::RejectionNotified,
                            );
                            self.global_search.reject_message = Some(r.as_user_message());
                        }
                        DoneReason::Cancelled => {
                            self.global_search.reject_message = Some("検索を中止しました".into());
                        }
                        _ => {}
                    }
                    changed = true;
                    stats_changed = true;
                    break;
                }
                Ok(SearchStreamEvent::Error(msg)) => {
                    self.global_search.done = true;
                    self.global_search.reject_message = Some(format!("エラー: {msg}"));
                    changed = true;
                    stats_changed = true;
                    break;
                }
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.global_search.done = true;
                    self.global_search.reject_message =
                        Some("検索結果を受信できませんでした".into());
                    changed = true;
                    stats_changed = true;
                    break;
                }
            }
        }
        if stats_changed {
            self.update_global_search_address();
        }
        self.poll_search_page_edit_prepare(ctx);
        if changed {
            // docs §10.4.3: 順序再評価は 1 秒毎で十分 (頻繁な入れ替えでチラつかない)
            let should_resort = match self.global_search.last_sort_at {
                None => true,
                Some(t) => t.elapsed() >= Duration::from_millis(RESORT_INTERVAL_MS),
            };
            if should_resort || self.global_search.done {
                // 集約状態 (containers / all_hits) は accumulate_hit が更新済み。items
                // 差し替えは「今 items が検索結果ビュー」のときだけ走らせる。実フォルダ /
                // ZIP / PDF を開いている間に rebuild すると、ユーザーが見ているグリッドが
                // 検索結果で上書きされて画面がちらつく (rating 変更経路と同じ条件)。
                if self.items_are_global_search_view {
                    self.rebuild_items_from_global_search();
                }
                self.global_search.last_sort_at = Some(Instant::now());
            }
        }
        if !self.global_search.done {
            // worker event は callback が ROOT を起こす。即時 repaint は、この frame の
            // drain 予算で channel に event が残った可能性がある場合だけ要求する。
            if events_processed >= MAX_EVENTS_PER_FRAME {
                ctx.request_repaint();
            } else {
                // callback 取りこぼし時の保険。delayed request は pass ごとに消えるため、
                // pending 中は poll owner が毎 pass 再武装する。
                ctx.request_repaint_after(Duration::from_millis(1000));
            }
        }
    }

    pub(crate) fn poll_search_page_edit_prepare(&mut self, ctx: &egui::Context) {
        if matches!(
            self.global_search.pending,
            Some(SearchProducer::Everything { .. })
        ) && !self.everything_running_is_current()
        {
            self.cancel_everything_search();
            return;
        }
        let Some(mut prepare) = self.global_search.page_edit_prepare.take() else {
            return;
        };
        let mut rebuild = false;
        let mut search_perf_section = None;
        for _ in 0..MAX_EVENTS_PER_FRAME {
            #[cfg(test)]
            if prepare.hold_ready_for_test && prepare.held_ready_for_test.is_some() {
                break;
            }
            #[cfg(test)]
            let received = prepare
                .held_ready_for_test
                .take()
                .map(Ok)
                .unwrap_or_else(|| prepare.rx.try_recv());
            #[cfg(not(test))]
            let received = prepare.rx.try_recv();
            let output = match received {
                Ok(output) => output,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    crate::perf::stall::PollSection::ensure(
                        &mut search_perf_section,
                        crate::perf::stall::PollPart::SearchEvents,
                    );
                    prepare.in_flight = None;
                    prepare.desired = None;
                    if matches!(
                        self.global_search.pending,
                        Some(SearchProducer::Everything { .. })
                    ) {
                        self.global_search.pending = None;
                        self.global_search.reject_message =
                            Some("検索結果を準備できませんでした。もう一度検索してください".into());
                    }
                    break;
                }
            };
            crate::perf::stall::PollSection::ensure(
                &mut search_perf_section,
                crate::perf::stall::PollPart::SearchEvents,
            );
            match output {
                SearchPrepareOutput::EverythingData(dataset) => {
                    if self.everything_running_is_current() {
                        self.queue_everything_view(&mut prepare, dataset, None);
                    } else {
                        self.retire_smart_folder_payloads([Box::new(dataset)
                            as crate::app::smart_folder::RetiredSmartFolderPayload]);
                        self.global_search.page_edit_prepare = Some(prepare);
                        self.cancel_everything_search();
                        return;
                    }
                }
                SearchPrepareOutput::EverythingFailed(message) => {
                    self.global_search.reject_message = Some(message);
                    self.global_search.pending = None;
                    prepare.desired = None;
                }
                SearchPrepareOutput::RatedBatch(sequence, hits, provenance) => {
                    if sequence == prepare.rated_batch_sequence.wrapping_add(1) {
                        prepare.rated_batch_sequence = sequence;
                        #[cfg(test)]
                        {
                            prepare.metrics.rated_batches = sequence;
                        }
                        for hit in &hits {
                            let mut hit = hit.clone();
                            if let Some(stars) =
                                self.rating_session_value_for_key(&hit_rating_key(&hit.path))
                            {
                                hit.stars = stars;
                            }
                            self.global_search.accumulate_hit(&hit);
                        }
                        // Even a superseded rating read carries new independent hits. Its
                        // membership is rebuilt from fresh facts before a Ready can adopt.
                        if !provenance.accepts(self.rating_session_write_generation) {
                            rebuild = self.items_are_global_search_view;
                        }
                        let should_resort = self.global_search.last_sort_at.is_none_or(|at| {
                            at.elapsed() >= Duration::from_millis(RESORT_INTERVAL_MS)
                        });
                        if should_resort || self.global_search.done {
                            rebuild = self.items_are_global_search_view;
                            self.global_search.last_sort_at = Some(Instant::now());
                        }
                    }
                }
                SearchPrepareOutput::Ready(wish, prepared) => {
                    let _section = crate::perf::stall::PollSection::start(
                        crate::perf::stall::PollPart::PreparedAdoption,
                    );
                    #[cfg(test)]
                    if prepare.hold_ready_for_test {
                        prepare.held_ready_for_test =
                            Some(SearchPrepareOutput::Ready(wish, prepared));
                        break;
                    }
                    if prepare.in_flight != Some(wish.sequence) {
                        if matches!(wish.source, SearchProjection::Everything { .. }) {
                            self.retire_smart_folder_payloads([Box::new((wish, prepared))
                                as crate::app::smart_folder::RetiredSmartFolderPayload]);
                        }
                        continue;
                    }
                    prepare.in_flight = None;
                    let latest = prepare
                        .desired
                        .as_ref()
                        .is_some_and(|desired| desired.sequence == wish.sequence);
                    let mut same_surface = self.global_search.active
                        && wish.run_sequence == self.global_search.run_sequence
                        && self.search_projection_is_current(&wish)
                        && (matches!(wish.source, SearchProjection::Metadata)
                            || wish.filters == self.global_search.filters)
                        && wish.visibility == self.settings.file_type_visibility
                        && wish.visibility == self.global_search.visibility
                        && wish.context == self.virtual_list_context_id()
                        && wish.source_generation == self.items_generation
                        && (self.items_are_global_search_view
                            || !self.global_search.last_executed.is_empty()
                            || matches!(wish.source, SearchProjection::Everything { .. }))
                        && (matches!(wish.source, SearchProjection::Everything { .. })
                            || wish.view == self.global_search.view())
                        && wish.sort_mode == self.global_search.sort_mode
                        && wish.order_request
                            == without_lazy_metric_request(
                                crate::rating_sort::ListingOrderRequest::from_settings(
                                    &self.settings,
                                ),
                            )
                        && wish.rating_filter == self.effective_rating_filter()
                        && wish.rating_preview == self.rating_preview_recipe()
                        && wish.done == self.global_search.done;
                    let resources = SearchMetadataResources::for_app(self);
                    same_surface &= prepared
                        .thumbnail_owner
                        .is_current(&resources.thumbnail_owner);
                    same_surface &= prepared.metadata.is_current(&resources);
                    if latest && same_surface {
                        // Exiting the outgoing draft can publish a page-edit write. Do that
                        // before checking this snapshot or capturing the viewer's old indices.
                        self.end_page_edit_tools_before_items_adoption(
                            "search_projection",
                            &prepared.items,
                        );
                        if matches!(wish.source, SearchProjection::Everything { .. }) {
                            self.finish_everything_edit_boundary();
                        }
                        // replace_search_view_items clears the outgoing index maps. Publish any
                        // dirty view-trim row before the stamp check, so that write cannot make
                        // this prepared projection stale inside the accepted swap.
                        self.persist_pending_view_trim_state();
                    }
                    if latest
                        && same_surface
                        && prepared
                            .rating_provenance
                            .accepts(self.rating_session_write_generation)
                        && prepared.rating_provenance.session_generation
                            == wish.rating_write_generation
                        && crate::page_edit_write_epoch::PAGE_EDIT_WRITES
                            .accepts(prepared.page_edits.stamp)
                        && self.ring_picker.as_ref().is_some_and(|picker| {
                            picker.owner == self.virtual_list_context_id()
                                && picker.anchor.item_key.as_ref().is_some_and(|key| {
                                    !prepared.items.iter().any(|item| item.perf_key() == *key)
                                })
                        })
                    {
                        self.finish_rating_picker_before_source_adoption();
                        rebuild = true;
                        same_surface = false;
                    }
                    if latest
                        && same_surface
                        && crate::page_edit_write_epoch::PAGE_EDIT_WRITES
                            .accepts(prepared.page_edits.stamp)
                        && prepared
                            .rating_provenance
                            .accepts(self.rating_session_write_generation)
                        && prepared.rating_provenance.session_generation
                            == wish.rating_write_generation
                    {
                        // Adoption already proved this exact source/run/query. Read its
                        // validation facts here: Done can precede the initial empty Ready,
                        // so the earlier view wish must not freeze an unvalidated outcome.
                        let metadata_applied = (matches!(wish.source, SearchProjection::Metadata)
                            && !wish.query.trim().is_empty()
                            && self.global_search.reject_message.is_none()
                            && self.global_search.metadata_run.query == wish.query
                            && (self.global_search.done || prepare.raw_batch_sequence > 0))
                            .then(|| MetadataAppliedSpec {
                                query: wish.query.clone(),
                                filters: wish.filters.clone(),
                            });
                        let accept_started = Instant::now();
                        #[cfg(test)]
                        {
                            prepare.metrics.lookup_passes = prepared.lookup_passes;
                            prepare.metrics.looked_up_keys = prepared.looked_up_keys;
                        }
                        let intent = std::mem::replace(
                            &mut prepare.desired.as_mut().unwrap().rating_adoption,
                            crate::rating_membership::RatingAdoptionIntent::Reconcile,
                        );
                        let rating_sort_failed = prepared.rating_sort_failed;
                        let mut payload = Some(prepared);
                        if !self.adopt_prepared_search_view(wish.adoption.clone(), |app| {
                            let prepared = payload.take().unwrap();
                            let membership = (app.items_are_global_search_view
                                && app.search_projection_reuses_accepted_dataset(&wish.source))
                            .then(|| app.capture_rating_membership());
                            let viewer = membership
                                .as_ref()
                                .map(|_| app.prepare_rating_membership_items_swap(&prepared.items));
                            if let Some(values) = prepared.hit_rating_values.as_ref() {
                                for hit in &mut app.global_search.all_hits {
                                    if let Some(stars) = values.get(&hit_rating_key(&hit.path)) {
                                        hit.stars = *stars;
                                    }
                                }
                            }
                            // Source selection belongs to this accepted prepared list; unchanged contexts are untouched.
                            for (idx, item) in app.items.iter().enumerate() {
                                if let GridItem::Video(path) | GridItem::Audio(path) = item {
                                    let key = crate::path_key::normalize_keep_drive(path);
                                    if app.video_thumb_overrides.get(&key)
                                        != prepared.video_thumb_overrides.get(&key)
                                    {
                                        if let Some(thumbnail) = app.thumbnails.get_mut(idx) {
                                            *thumbnail = ThumbnailState::Pending;
                                        }
                                    }
                                }
                            }
                            app.video_thumb_overrides = prepared.video_thumb_overrides;
                            app.search_drilled_folder_counts = prepared.drilled_counts;
                            if let Some(thumbnails) = prepared.thumbnail_init {
                                app.install_search_thumbnail_workers(
                                    thumbnails.cache,
                                    thumbnails.catalog,
                                );
                            }
                            if matches!(wish.source, SearchProjection::Everything { .. }) {
                                // This accepted producer is complete. The shared video loader
                                // must use its completed-list path from the first install.
                                app.global_search.done = true;
                            }
                            app.replace_search_view_items_with_ratings(
                                prepared.items,
                                prepared.image_metas,
                                prepared.ratings,
                                wish.survivor_order.is_some(),
                                Some(prepared.page_identity_index),
                                if membership.is_some() {
                                    SearchItemsRebuild::DeferredRatingMembership
                                } else {
                                    SearchItemsRebuild::Ordinary
                                },
                                prepared.metadata,
                                prepared.drill_branches,
                            );
                            app.install_prepared_page_edits(prepared.page_edits);
                            app.accept_search_projection(&wish, metadata_applied);
                            #[cfg(test)]
                            if matches!(wish.source, SearchProjection::Metadata) && wish.done {
                                crate::ime_focus::typing_probe::job(
                                    "metadata",
                                    &wish.query,
                                    if app.global_search.reject_message.is_some() {
                                        crate::ime_focus::typing_probe::Outcome::Rejected
                                    } else {
                                        crate::ime_focus::typing_probe::Outcome::Delivered(
                                            app.items.len(),
                                        )
                                    },
                                );
                            }
                            if let Some(viewer) = viewer {
                                app.finish_rating_membership_viewer_swap(viewer);
                            }
                            if let Some(membership) = membership {
                                // Source/visibility checks consume paired identities. An
                                // outgoing reader index must never inspect a newly inserted
                                // hidden row before its exact transfer finishes.
                                app.rebuild_visible_indices_for_rating_adoption();
                                app.adopt_rating_membership(membership, intent);
                            }
                        }) {
                            if matches!(wish.source, SearchProjection::Everything { .. }) {
                                self.global_search.pending = None;
                            }
                            self.retire_smart_folder_payloads([Box::new((wish, payload))
                                as crate::app::smart_folder::RetiredSmartFolderPayload]);
                            prepare.desired = None;
                            continue;
                        }
                        if rating_sort_failed {
                            self.show_feedback_warning(
                                "評価順を読み込めなかったため名前順で表示しました".into(),
                            );
                        }
                        self.restore_search_selection_after_prepare();
                        self.update_global_search_address();
                        if matches!(wish.source, SearchProjection::Everything { .. }) {
                            crate::logger::log(format!(
                                "everything: adopt run={} context={:?} count={} elapsed_ms={:.3}",
                                wish.run_sequence,
                                wish.context,
                                self.items.len(),
                                accept_started.elapsed().as_secs_f64() * 1000.0
                            ));
                        }
                        #[cfg(test)]
                        {
                            prepare.metrics.ui_accept_ms =
                                accept_started.elapsed().as_secs_f64() * 1000.0;
                        }
                        // Future projections reuse the adopted pool. No second Search pool or
                        // persistent bootstrap state is kept by the prepare worker.
                        let _ = prepare.tx.send(SearchPrepareCommand::MetadataResources(
                            SearchMetadataResources::for_app(self),
                        ));
                        prepare.desired = None;
                    } else if !self.global_search.active
                        || !self.items_are_global_search_view
                            && wish.source_generation != self.items_generation
                    {
                        prepare.desired = None;
                        if latest && matches!(wish.source, SearchProjection::Everything { .. }) {
                            self.global_search.pending = None;
                        }
                        self.retire_smart_folder_payloads([Box::new((wish, prepared))
                            as crate::app::smart_folder::RetiredSmartFolderPayload]);
                    } else {
                        crate::logger::log(format!(
                            "[RATING] stale search prepare context={:?} sequence={} latest={} surface={} facts={:?} current_facts={:?} prepared_session={} wish_session={} current_session={}",
                            wish.context,
                            wish.sequence,
                            latest,
                            same_surface,
                            prepared.rating_provenance.stamp,
                            crate::rating_db::RATING_WRITES.sample(),
                            prepared.rating_provenance.session_generation,
                            wish.rating_write_generation,
                            self.rating_session_write_generation,
                        ));
                        #[cfg(test)]
                        {
                            prepare.metrics.stale_rejections += 1;
                        }
                        self.retire_smart_folder_payloads([Box::new((wish, prepared))
                            as crate::app::smart_folder::RetiredSmartFolderPayload]);
                    }
                }
                SearchPrepareOutput::Retry(wish) => {
                    if prepare.in_flight == Some(wish.sequence) {
                        prepare.in_flight = None;
                    }
                }
                SearchPrepareOutput::Failed(wish, error) => {
                    if prepare.in_flight == Some(wish.sequence) {
                        prepare.in_flight = None;
                        if prepare
                            .desired
                            .as_ref()
                            .is_some_and(|desired| desired.sequence == wish.sequence)
                        {
                            prepare.desired = None;
                            crate::logger::log(format!("search-page-edit-prepare: {error}"));
                            if matches!(wish.source, SearchProjection::Everything { .. }) {
                                self.global_search.pending = None;
                                self.global_search.reject_message = Some(
                                    "検索結果を準備できませんでした。もう一度検索してください"
                                        .into(),
                                );
                            }
                            self.show_feedback_warning(
                                "[検索結果を準備できませんでした]".to_string(),
                            );
                        }
                    }
                }
            }
        }
        if self.global_search.active && prepare.in_flight.is_none() && !rebuild {
            if let Some(wish) = prepare.desired.as_mut() {
                crate::perf::stall::PollSection::ensure(
                    &mut search_perf_section,
                    crate::perf::stall::PollPart::SearchEvents,
                );
                prepare.next_sequence = prepare.next_sequence.wrapping_add(1);
                wish.sequence = prepare.next_sequence;
                wish.source_generation = self.items_generation;
                wish.context = self.virtual_list_context_id();
                wish.through_batch = prepare.raw_batch_sequence;
                wish.rating_write_generation = self.rating_session_write_generation;
                wish.rating_preview = self.rating_preview_recipe();
                wish.done = self.global_search.done;
                // Both producers validate the thumbnail owner and catalog admission.
                // Retry with current resources after an owner replacement or cache clear.
                let _ = prepare.tx.send(SearchPrepareCommand::MetadataResources(
                    SearchMetadataResources::for_app(self),
                ));
                let _ = prepare.tx.send(SearchPrepareCommand::RatingWrites {
                    updates: self.rating_session_writes_after(0),
                    through_generation: self.rating_session_write_generation,
                });
                prepare.send_next();
            }
        }
        self.global_search.page_edit_prepare = Some(prepare);
        if rebuild {
            self.rebuild_items_from_global_search();
        }
        if self
            .global_search
            .page_edit_prepare
            .as_ref()
            .is_some_and(|p| p.in_flight.is_some())
        {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    #[cfg(test)]
    pub(crate) fn adopt_c1_search_results_for_test(
        &mut self,
        ctx: &egui::Context,
        paths: &[PathBuf],
        everything_source: bool,
    ) {
        if everything_source {
            let items = paths
                .iter()
                .map(|path| {
                    if path.extension().is_some_and(|ext| {
                        crate::folder_tree::is_audio_ext(
                            &ext.to_string_lossy().to_ascii_lowercase(),
                        )
                    }) {
                        GridItem::Audio(path.clone())
                    } else {
                        GridItem::Video(path.clone())
                    }
                })
                .collect();
            let dataset = everything::tests::dataset(items);
            everything::tests::adopt(self, ctx, "c1-search", dataset);
        } else {
            tests::g1_publish_search_hits(self, ctx, paths);
        }
    }

    #[cfg(test)]
    pub(crate) fn begin_search_page_edit_prepare_for_test(&mut self, ctx: &egui::Context) {
        self.global_search.active = true;
        self.global_search.last_executed = "test".into();
        self.global_search.metadata_run = MetadataAppliedSpec {
            query: "test".into(),
            filters: self.global_search.filters.clone(),
        };
        self.global_search.page_edit_prepare = Some(
            SearchPageEditPrepare::spawn(
                ctx,
                crate::app::page_edit_snapshot::PageEditAvailability::for_app(self),
                self.settings.file_type_visibility.clone(),
                self.settings.thumbnail_source_discovery_snapshot(),
                SearchMetadataResources::for_app(self),
            )
            .unwrap(),
        );
        self.rebuild_items_from_global_search();
    }

    #[cfg(test)]
    pub(crate) fn hold_next_search_ready_for_test(&mut self) {
        self.global_search
            .page_edit_prepare
            .as_mut()
            .unwrap()
            .hold_ready_for_test = true;
    }

    #[cfg(test)]
    pub(crate) fn search_ready_is_held_for_test(&self) -> bool {
        self.global_search
            .page_edit_prepare
            .as_ref()
            .unwrap()
            .held_ready_for_test
            .is_some()
    }

    #[cfg(test)]
    pub(crate) fn release_search_ready_for_test(&mut self) {
        self.global_search
            .page_edit_prepare
            .as_mut()
            .unwrap()
            .hold_ready_for_test = false;
    }

    #[cfg(test)]
    pub(crate) fn search_prepare_metrics_for_test(&self) -> SearchPrepareTestMetrics {
        self.global_search
            .page_edit_prepare
            .as_ref()
            .unwrap()
            .metrics
    }

    #[cfg(test)]
    pub(crate) fn search_prepare_cancel_for_test(&self) -> Arc<AtomicBool> {
        Arc::clone(
            &self
                .global_search
                .page_edit_prepare
                .as_ref()
                .unwrap()
                .cancel,
        )
    }

    fn restore_search_selection_after_prepare(&mut self) {
        if let Some(target) = self.global_search.restore_select_path.take() {
            let index = self
                .items
                .iter()
                .position(|item| match item {
                    GridItem::SearchContainer { path, .. } => path == &target,
                    GridItem::Folder(path)
                    | GridItem::Image(path)
                    | GridItem::ZipFile(path)
                    | GridItem::PdfFile(path)
                    | GridItem::Video(path)
                    | GridItem::Audio(path)
                    | GridItem::ConvertibleArchive { path, .. } => {
                        crate::folder_tree::path_eq(path, &target)
                    }
                    GridItem::ZipImage { zip_path, .. } => zip_path == &target,
                    GridItem::PdfPage { pdf_path, .. } => pdf_path == &target,
                    _ => false,
                })
                .filter(|&index| self.idx_visible(index))
                .or_else(|| self.visible_indices.first().copied());
            if let Some(index) = index {
                self.move_grid_cursor(Some(index), crate::app::GridCursorIntent::Automatic);
                self.grid_scroll.set_reveal_requested(true);
            }
        }
    }

    /// 現在の view に応じて items を組み立て、軽量 helper で差し替える。
    ///
    /// Codex P2 指摘対応: フォルダ切替フルコース (catalog open / worker spawn /
    /// sidecar flush / settings save 等) は走らせず、items / image_metas /
    /// thumbnails / visible_indices と、Codex P2-1/P2-2 で指摘された
    /// search_filter / checked を整合させるだけに留める。
    pub(crate) fn rebuild_items_from_global_search(&mut self) {
        self.request_search_view_build(None);
    }

    pub(crate) fn publish_search_rating_writes(&mut self, updates: &[(String, u8)]) {
        if updates.is_empty() || !self.global_search.active {
            return;
        }
        let values: HashMap<_, _> = updates
            .iter()
            .map(|(key, stars)| (key.as_str(), *stars))
            .collect();
        for hit in &mut self.global_search.all_hits {
            if let Some(stars) = values.get(hit_rating_key(&hit.path).as_str()) {
                hit.stars = *stars;
            }
        }
        if let GlobalSearchView::DrilledInto {
            current_path,
            is_zip,
            ..
        } = self.global_search.view()
        {
            self.search_drilled_folder_counts =
                compute_drilled_subfolder_counts(&self.global_search, &current_path, is_zip);
        }
        if let Some(prepare) = self.global_search.page_edit_prepare.as_ref() {
            let _ = prepare.tx.send(SearchPrepareCommand::RatingWrites {
                updates: updates.to_vec(),
                through_generation: self.rating_session_write_generation,
            });
        }
        if self.items_are_global_search_view {
            let survivors = self.items.iter().map(GridItem::perf_key).collect();
            self.request_search_view_build(Some(survivors));
        }
    }

    pub(crate) fn set_search_rating_adoption_intent(
        &mut self,
        intent: crate::rating_membership::RatingAdoptionIntent,
    ) -> bool {
        if let Some(wish) = self
            .global_search
            .page_edit_prepare
            .as_mut()
            .and_then(|prepare| prepare.desired.as_mut())
        {
            wish.rating_adoption = intent;
            return true;
        }
        false
    }

    pub(crate) fn cancel_search_rating_adoption_intent(&mut self) {
        self.set_search_rating_adoption_intent(
            crate::rating_membership::RatingAdoptionIntent::Reconcile,
        );
    }

    fn capture_search_view_adoption(&mut self, view: &GlobalSearchView) -> SearchViewAdoption {
        use crate::app::{FacetRoute, FacetScope};
        use crate::app::{
            FolderNavHistoryEntry, FolderNavHistoryTarget, MainHistoryOperation,
            MainListSourceProof,
        };
        if !self.main_folder_history_available() {
            return SearchViewAdoption::Reprojection;
        }
        let navigation = self.capture_main_list_navigation(
            MainHistoryOperation::Restore { route: None },
            MainListSourceProof::Row,
        );
        // Search's root is a transparent overlay, not an entered child edge (?9.2.2).
        let origin = match &self.global_search.accepted {
            SearchAccepted::Everything {
                position: EverythingPosition::PhysicalChild { route, .. },
                ..
            } => Some(route.clone()),
            _ => self
                .top_level_grid_view
                .return_origin()
                .map(|origin| origin.route.clone()),
        }
        .filter(|route| !route.0.is_empty())
        .or_else(|| {
            navigation
                .source_location
                .as_ref()
                .map(|entry| entry.route.clone())
        })
        .unwrap_or_else(|| {
            FacetRoute::root(FacetScope::path(
                &crate::app::search_results_synthetic_path(),
            ))
        });
        let mut route = origin;
        if let GlobalSearchView::DrilledInto {
            container_root,
            current_path,
            is_zip,
        } = view
        {
            let root = if *is_zip {
                FacetScope::book(container_root, "")
            } else {
                FacetScope::path(container_root)
            };
            route = route.child(root);
            if !crate::folder_tree::path_eq(current_path, container_root) {
                if *is_zip {
                    if let Some(prefix) = relative_search_path(current_path, container_root) {
                        route = route
                            .child(FacetScope::book(container_root, &prefix.to_string_lossy()));
                    }
                } else if let Some(relative) = relative_search_path(current_path, container_root) {
                    let mut path = container_root.clone();
                    for component in relative.components() {
                        path.push(component);
                        route = route.child(FacetScope::path(&path));
                    }
                }
            }
        }
        let location = navigation
            .source_location
            .as_ref()
            .map(|entry| entry.location.clone())
            .unwrap_or_else(|| {
                FolderNavHistoryTarget::Path(crate::app::search_results_synthetic_path())
            });
        SearchViewAdoption::Main {
            navigation,
            destination: FolderNavHistoryEntry::new(location, route),
        }
    }

    fn adopt_prepared_search_view(
        &mut self,
        adoption: SearchViewAdoption,
        install: impl FnOnce(&mut Self),
    ) -> bool {
        // Opening the search bar only prepares a request; its previous physical rows
        // remain interactive. End their input lifetime only when search rows are adopted.
        let first_search_rows = !self.items_are_global_search_view;
        let session_before = self.grid_scroll.session();
        let install = move |app: &mut Self| {
            install(app);
            if first_search_rows && app.grid_scroll.session() == session_before {
                app.grid_scroll.renew_session();
            }
        };
        match adoption {
            SearchViewAdoption::Main {
                navigation,
                destination,
            } => {
                let input_owner = (self.facet_navigation.route() != &destination.route)
                    .then(|| self.capture_search_open_origin())
                    .flatten();
                let Some(adoption) = self.prepare_main_list_adoption(navigation, destination)
                else {
                    return false;
                };
                self.adopt_main_list_navigation(
                    adoption,
                    crate::app::MainListContextBoundaryPlan::None,
                    |app, _boundary| {
                        install(app);
                        if let Some(origin) = input_owner {
                            app.retire_search_open_input_focus(origin);
                        }
                        None
                    },
                )
            }
            SearchViewAdoption::Reprojection => {
                install(self);
                true
            }
        }
    }

    fn request_search_view_build(&mut self, survivor_order: Option<Vec<String>>) {
        if let Some(dataset) = self.everything_dataset_for_reprojection() {
            self.request_everything_view_build_with_survivors(dataset, survivor_order);
            return;
        }
        if self.global_search.reconcile_completed_drill() {
            self.update_global_search_address();
        }
        if self.global_search.page_edit_prepare.is_some() {
            self.global_search.maybe_auto_switch_aggregate();
            ensure_container_mtime_populated(&mut self.global_search);
            let context = self.virtual_list_context_id();
            let rating_filter = self.effective_rating_filter();
            let view = self.global_search.view();
            let adoption = self.capture_search_view_adoption(&view);
            let rating_preview = self.rating_preview_recipe();
            let updates = self.rating_session_writes_after(0);
            let prepare = self.global_search.page_edit_prepare.as_mut().unwrap();
            let rating_adoption = prepare
                .desired
                .as_ref()
                .map(|wish| wish.rating_adoption.clone())
                .unwrap_or(crate::rating_membership::RatingAdoptionIntent::Reconcile);
            prepare.next_sequence = prepare.next_sequence.wrapping_add(1);
            prepare.desired = Some(SearchViewWish {
                source: SearchProjection::Metadata,
                adoption,
                sequence: prepare.next_sequence,
                run_sequence: self.global_search.run_sequence,
                query: self.global_search.metadata_run.query.clone(),
                filters: self.global_search.metadata_run.filters.clone(),
                visibility: self.global_search.visibility.clone(),
                source_generation: self.items_generation,
                context,
                through_batch: prepare.raw_batch_sequence,
                view,
                sort_mode: self.global_search.sort_mode,
                order_request: without_lazy_metric_request(
                    crate::rating_sort::ListingOrderRequest::from_settings(&self.settings),
                ),
                rating_write_generation: self.rating_session_write_generation,
                rating_preview,
                rating_adoption,
                rating_filter,
                done: self.global_search.done,
                survivor_order,
            });
            let _ = prepare.tx.send(SearchPrepareCommand::RatingWrites {
                updates,
                through_generation: self.rating_session_write_generation,
            });
            prepare.send_next();
            return;
        }
        // Codex P3 対応: DrilledInto ビューで done=true rebuild を迎えたとき、
        // `build_drilled_items` は `ensure_container_mtime_populated` を呼ばないため
        // mtime が埋まらないまま残る。結果、その状態で `global_search_ctrl_nav`
        // (Ctrl+↑↓) が `sort_containers_with_mode` を Newer/Older ソートを mtime=None
        // で走らせてしまう。view に関わらず rebuild の入口で populate しておく
        // (done 未達なら関数内で no-op)。
        // ストリーミング中の自動ビュー切替 (一覧 ⇄ 集約) を rebuild の都度評価する
        // (§4.3.2)。aggregate_auto が下りていれば no-op。
        self.global_search.maybe_auto_switch_aggregate();
        ensure_container_mtime_populated(&mut self.global_search);
        // Codex 3rd P1 fix: ★一時解除中 (= effective filter [true;6]) を Ctrl+G drill view
        // にも反映。旧版は settings.rating_filter を直接使っていたため、suppress 発動して
        // も drill 内で未評価 hits が build_drilled_items 側で落とされていた。
        let adoption = self.capture_search_view_adoption(&self.global_search.view());
        let rating_filter = self.effective_rating_filter();
        let order_request = without_lazy_metric_request(
            crate::rating_sort::ListingOrderRequest::from_settings(&self.settings),
        );
        let sort_order = order_request.standard_fallback();
        if matches!(
            order_request,
            crate::rating_sort::ListingOrderRequest::Rating(_)
        ) {
            self.show_feedback_warning("評価順を準備できなかったため名前順で表示しました".into());
        }
        // Badge counts and rows belong to one accepted projection, including the fallback path.
        let drilled_counts = match self.global_search.view() {
            GlobalSearchView::DrilledInto {
                ref current_path,
                is_zip,
                ..
            } => compute_drilled_subfolder_counts(&self.global_search, current_path, is_zip),
            _ => HashMap::new(),
        };
        let (items, image_metas, drill_branches) = match self.global_search.view() {
            GlobalSearchView::Flat => {
                let (items, metas) = build_flat_items(
                    &self.global_search,
                    sort_order,
                    &rating_filter,
                    self.settings.listing_shuffle_seed,
                );
                (items, metas, HashSet::new())
            }
            GlobalSearchView::Aggregated => {
                let (items, metas) = build_aggregated_items(&mut self.global_search);
                (items, metas, HashSet::new())
            }
            GlobalSearchView::DrilledInto {
                ref current_path,
                is_zip,
                ..
            } => build_drilled_items_with_recipe(
                &self.global_search,
                current_path,
                is_zip,
                sort_order,
                &rating_filter,
                &Default::default(),
                self.settings.listing_shuffle_seed,
            ),
        };
        if !self.adopt_prepared_search_view(adoption, |app| {
            app.search_drilled_folder_counts = drilled_counts;
            app.replace_search_view_items_with_ratings(
                items,
                image_metas,
                None,
                false,
                None,
                SearchItemsRebuild::Ordinary,
                SearchMetadataInstall::Existing,
                drill_branches,
            );
            // No prepared projection follows this route, so the list reads its own edits.
            app.schedule_row_page_edit_prepare(0, None);
        }) {
            return;
        }
        // BS 戻りのカーソル位置復帰。target が見つからない・非表示のときは
        // 「先頭の表示中アイテム」にフォールバックする (selected=None のままだと
        // 次の方向キーで idx 0 に飛んでしまうため)。
        if let Some(target) = self.global_search.restore_select_path.take() {
            let idx_opt = self.items.iter().position(|it| match it {
                GridItem::SearchContainer { path, .. } => path == &target,
                GridItem::Folder(p)
                | GridItem::Image(p)
                | GridItem::ZipFile(p)
                | GridItem::PdfFile(p) => p == &target,
                GridItem::ZipImage { zip_path, .. } => zip_path == &target,
                GridItem::PdfPage { pdf_path, .. } => pdf_path == &target,
                _ => false,
            });
            let resolved = idx_opt
                .filter(|&idx| self.idx_visible(idx))
                .or_else(|| self.visible_indices.first().copied());
            if let Some(idx) = resolved {
                self.move_grid_cursor(Some(idx), crate::app::GridCursorIntent::Automatic);
                self.grid_scroll.set_reveal_requested(true);
            }
        }
        self.update_global_search_address();
    }

    /// SearchContainer をダブルクリックしたときの遷移。
    /// 絞り込みビューに切り替える (docs §10.3 [3] 絞り込みビュー)。
    /// 実フォルダ全体ではなく「検索にヒットしたものだけ (+ ヒットを含む子フォルダ)」
    /// を表示する。
    pub(crate) fn drill_into_container(&mut self, container: PathBuf, is_zip: bool) {
        self.retire_main_list_requests_for_surface_switch();
        // ドリルインはユーザーの明示操作 → 自動ビュー切替を止める (§4.3.2 (c))。
        self.global_search.aggregate_auto = false;
        self.global_search.drill = Some(DrillState {
            container_root: container.clone(),
            current_path: container,
            is_zip,
        });
        self.rebuild_items_from_global_search();
    }

    /// 絞り込みビューで子フォルダのセルをクリックしたとき、そのフォルダに潜る。
    /// container_root と is_zip は不変、current_path だけ更新する。
    pub(crate) fn drill_into_subfolder(&mut self, sub_path: PathBuf) {
        if let Some(d) = self.global_search.drill.clone() {
            self.retire_main_list_requests_for_surface_switch();
            self.global_search.drill = Some(DrillState {
                current_path: sub_path,
                ..d
            });
            self.rebuild_items_from_global_search();
        }
    }

    /// Ctrl+G 絞り込みビューで PDF / ZIP / (通常の load_folder 経路に載るサブフォルダ) を
    /// 開いた時点で、`current_path` をその path に進めるためのヘルパ。
    ///
    /// 2026-04 ユーザー報告バグ: 「Ctrl+G → folder drill → PDF を開く → BS で戻ると
    /// PDF 一覧をスキップして Aggregated に飛んでしまう」の修正。
    ///
    /// 仕組み: `drill_back_one_level` は
    /// - `current_path == container_root` なら Aggregated に戻る
    /// - そうでなければ `current_path.parent()` に戻る
    /// という状態機械。PDF を開いた時点で `current_path=pdf_path` に進めておけば、
    /// BS で `parent(pdf_path)=folder_path` に戻り、folder の drilled view
    /// (ヒット一覧) が再描画される。2 段目 BS で Aggregated に戻る。
    ///
    /// `drill_into_subfolder` と違って `rebuild_items_from_global_search` は
    /// **呼ばない**。呼び出し側の `load_pdf_as_folder` / `load_zip_as_folder` /
    /// `load_folder` が items を PDF ページ / ZIP エントリ / フォルダ内容で埋める
    /// ため、ここで drilled view の items に書き戻すと PDF ページ表示が潰れる。
    ///
    /// `global_search.active` が false、または `view == Aggregated` のときは no-op。
    pub(crate) fn advance_drilled_current_path(&mut self, p: &Path) {
        self.advance_drilled_current_path_with_admission(p, &EverythingChildAdmission::Descend);
    }

    pub(crate) fn advance_drilled_current_path_with_admission(
        &mut self,
        p: &Path,
        child: &EverythingChildAdmission,
    ) {
        if !self.global_search.active {
            return;
        }
        if self.accept_everything_physical_child(p, child) {
            return;
        }
        self.cancel_pending_folder_nav();
        if let Some(d) = self.global_search.drill.clone() {
            // 既にドリルイン中: current_path を開いた PDF/ZIP/サブフォルダへ進める。
            self.global_search.drill = Some(DrillState {
                current_path: p.to_path_buf(),
                ..d
            });
        } else {
            // 一覧 (Flat) ビューから直接 PDF を開いたケース (Codex P2)。
            // container_root = current_path = p の 1 段ドリルを確立しておくと、
            // BS 1 回で drill_back_to_top → 一覧ビューへ戻れる。これをしないと
            // drill=None のまま PDF ページ表示に居続け、BS が一覧へ戻れなくなる
            // (最上位での BS は no-op、検索の終了は ESC のみ)。
            let is_zip = self
                .global_search
                .all_hits
                .iter()
                .find(|hit| crate::folder_tree::path_eq(Path::new(&hit.path), p))
                .map(|hit| hit.kind == IndexKind::Zip)
                .unwrap_or_else(|| {
                    p.extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| {
                            crate::folder_tree::is_zip_extension(&ext.to_ascii_lowercase())
                        })
                        || crate::folder_tree::is_convertible_archive_path(p)
                });
            self.global_search.drill = Some(DrillState {
                container_root: p.to_path_buf(),
                current_path: p.to_path_buf(),
                is_zip,
            });
        }
        // 新しい current_path をブレッドクラムに反映。load_pdf_as_folder 等が
        // 後で self.address を raw パスで上書きするが、そこでも再度
        // `update_global_search_address` を呼んで元に戻す構造にしているので
        // 最終的にこのブレッドクラムが表示される。
        self.update_global_search_address();
    }

    /// トップレベル (一覧 or 集約) に戻る (drill-down 状態から)。
    /// 戻り先は `aggregate` の値で決まる (§4.3.2 の導出モデル)。
    pub(crate) fn drill_back_to_top(&mut self) {
        self.retire_main_list_requests_for_surface_switch();
        // Ctrl+G drill-back は load_folder を経由しないため、suppression の subtree
        // 外判定が走らない。ユーザー視点では「本から出た」ので復元する (Codex High 指摘)。
        self.restore_rating_filter_suppression();
        // 戻った先で当該 SearchContainer にカーソルを再選択する。
        if let Some(d) = &self.global_search.drill {
            self.global_search.restore_select_path = Some(d.container_root.clone());
        }
        self.global_search.drill = None;
        self.rebuild_items_from_global_search();
    }

    /// BS キー (または drill-back ボタン) が押されたときの「一段戻る」処理。
    /// - current_path == container_root: Aggregated ビューに戻る
    /// - container_root の下に居る: 親フォルダに戻る
    pub(crate) fn drill_back_one_level(&mut self) {
        if self.return_from_everything_child(everything::EverythingReturn::Parent) {
            return;
        }
        let Some(d) = self.global_search.drill.clone() else {
            return;
        };
        if crate::folder_tree::path_eq(&d.current_path, &d.container_root) {
            self.drill_back_to_top();
        } else if let Some(parent) = d.current_path.parent() {
            let parent_pb = parent.to_path_buf();
            // container_root 外へは出さない (出るならトップレベルに戻る)
            if path_is_under_or_eq(&parent_pb, &d.container_root) {
                // suppression anchor (= 開いたコンテナ) の subtree 内に
                // 留まっているので、★一時解除を維持する (Codex P2)。
                // 「本の中で上の階層へ戻った」だけで未評価の中身が再非表示に
                // なると挙動が一貫しない。完全に外へ出る (= drill_back_to_top)
                // 経路でだけ復元する。
                // 戻った先 (parent) で「直前に居たサブフォルダ」にカーソル復帰
                self.global_search.restore_select_path = Some(d.current_path.clone());
                self.retire_main_list_requests_for_surface_switch();
                self.global_search.drill = Some(DrillState {
                    current_path: parent_pb,
                    ..d
                });
                self.rebuild_items_from_global_search();
            } else {
                self.drill_back_to_top();
            }
        } else {
            self.drill_back_to_top();
        }
    }

    /// フルスクリーン中の Ctrl+↑↓: 絞り込みビューの next/prev フォルダに跨って
    /// 移動し、その先頭 image-like をそのままフルスクリーンで開く。
    /// fs ツリー DFS (start_folder_nav) は検索
    /// コンテナの外に出てしまうので、Ctrl+G 中はこちらのルートを使う。
    ///
    /// 移動先に直接の image-like が無い (サブフォルダ配下にしかない) ケースは
    /// スキップしてさらに次の候補に進む。対象が見つかるまで前後方向に進み、
    /// フラットリスト全体に対象が無ければ元の位置に戻して何もしない。
    pub(crate) fn global_search_ctrl_nav_fullscreen(
        &mut self,
        ctx: &egui::Context,
        forward: bool,
    ) -> bool {
        if matches!(
            self.global_search.accepted,
            SearchAccepted::Everything { .. }
        ) {
            return false;
        }
        // global_search_ctrl_nav が動かすのは drill state だけなので、進めたかは
        // drill の変化で判定する。
        let before_drill = self.global_search.drill.clone();
        loop {
            let prev_drill = self.global_search.drill.clone();
            self.global_search_ctrl_nav(forward);
            if self.global_search.drill == prev_drill {
                // これ以上進めない → 元の drill に戻す (fs_cache を綺麗に戻すため再 rebuild)
                if self.global_search.drill != before_drill {
                    self.global_search.drill = before_drill;
                    self.rebuild_items_from_global_search();
                }
                // 「最後/最初の検索結果です」ヒントを中央に表示
                self.fs_boundary_hint = Some(crate::ui_fullscreen::FsBoundaryHint::SearchEnd {
                    forward,
                    at: std::time::Instant::now(),
                });
                return false;
            }
            // rebuild_items_from_global_search 済みなので visible_indices を見て
            // image-like アイテムがあるか判定する。無ければ次の候補へ。
            let image_idx = self
                .visible_indices
                .iter()
                .copied()
                .find(|&i| is_fullscreen_target(self.items.get(i)));
            if let Some(idx) = image_idx {
                self.open_fullscreen_from_fs_navigation(
                    ctx,
                    idx,
                    crate::app::HistoryTrigger::UserChosen,
                );
                self.move_grid_cursor(Some(idx), crate::app::GridCursorIntent::Automatic);
                self.grid_scroll.set_reveal_requested(true);
                self.update_last_selected_image();
                return true;
            }
            // 画像が無い (Folder 枝しかない) 候補はスキップしてさらに次へ
        }
    }

    /// Ctrl+↑↓: 絞り込みビューでヒットを含むフォルダを DFS 順で前後に移動する。
    /// - forward=true: 次のフォルダ
    /// - forward=false: 前のフォルダ
    ///
    /// 現在のコンテナツリーの末端に到達したら **次のコンテナのルートへ跨ぐ**
    /// (docs §10.3 Ctrl+↑↓ が全ヒットを 1 本のフラットリストとして巡回する)。
    /// 全体の先頭/末端まで行ったらそこで停止 (循環はしない)。
    pub(crate) fn global_search_ctrl_nav(&mut self, forward: bool) {
        if matches!(
            self.global_search.accepted,
            SearchAccepted::Everything { .. }
        ) {
            return;
        }
        let Some(d) = self.global_search.drill.clone() else {
            return;
        };
        let container_root = d.container_root;
        let current_path = d.current_path;

        // 現コンテナを Aggregated と同じ並び順で求め、その中での位置を取る。
        let containers =
            sort_containers_with_mode(&self.global_search.containers, self.global_search.sort_mode);
        let Some(cur_idx) = containers
            .iter()
            .position(|c| crate::folder_tree::path_eq(&c.path, &container_root))
        else {
            return;
        };
        let cur = &containers[cur_idx];

        // 現コンテナ subtree の DFS リスト。container_root を起点として subtree 内に
        // 閉じて列挙するので、親コンテナと subset コンテナがネストしていても
        // 「2025-11-30 (container_root) → サブフォルダ → 次のコンテナ root」の順で素直に辿れる。
        let dfs: Vec<PathBuf> = match cur.kind {
            SearchContainerKind::Folder => {
                collect_hit_folders_dfs(&self.global_search.all_hits, &container_root)
            }
            SearchContainerKind::Zip => vec![container_root.clone()],
        };
        let dfs_pos = dfs
            .iter()
            .position(|p| crate::folder_tree::path_eq(p, &current_path));

        // 1) 現コンテナ subtree 内での次/前を試す。
        if let Some(i) = dfs_pos {
            let within = if forward {
                dfs.get(i + 1).cloned()
            } else if i > 0 {
                Some(dfs[i - 1].clone())
            } else {
                None
            };
            if let Some(next_path) = within {
                self.retire_main_list_requests_for_surface_switch();
                self.global_search.drill = Some(DrillState {
                    container_root: container_root.clone(),
                    current_path: next_path,
                    is_zip: false,
                });
                self.rebuild_items_from_global_search();
                return;
            }
        }

        // 2) subtree を抜けた → 次/前のコンテナの container_root へジャンプ。
        //    これにより `> output > 2025-12-30-1` のような次コンテナ深部への
        //    ワープを避け、検索結果一覧の「次のヒット」へ素直に進む。
        let next_container_idx = if forward {
            cur_idx.checked_add(1).filter(|&i| i < containers.len())
        } else {
            cur_idx.checked_sub(1)
        };
        let Some(next_idx) = next_container_idx else {
            return;
        };
        let next = &containers[next_idx];
        self.global_search.drill = Some(DrillState {
            container_root: next.path.clone(),
            current_path: next.path.clone(),
            is_zip: matches!(next.kind, SearchContainerKind::Zip),
        });
        self.retire_main_list_requests_for_surface_switch();
        self.rebuild_items_from_global_search();
    }

    /// Ctrl+G アドレスバー表示を現在の view に合わせて更新する。
    /// - Aggregated: `🌐 アイテム検索: "query" (N 件)`
    /// - DrilledInto: `🌐 アイテム検索: "query" > container_name > sub_path...`
    pub(crate) fn update_global_search_address(&mut self) {
        if let Some(label) = self.global_search_location_label() {
            self.address = label;
        }
    }

    /// 検索の現在地表示。アドレス欄の編集中テキストに依存せず、表示も更新しない。
    pub(crate) fn global_search_location_label(&self) -> Option<String> {
        if let Some(label) = self.everything_location_label() {
            return Some(label);
        }
        if !self.global_search.active {
            return None;
        }
        if self.global_search.source == SearchSource::Everything
            && matches!(
                self.global_search.accepted,
                SearchAccepted::Metadata { applied: None }
            )
            && !self.items_are_global_search_view
            && self.global_search.drill.is_none()
        {
            return Some("Everything 検索".to_string());
        }
        let query = match &self.global_search.accepted {
            SearchAccepted::Metadata {
                applied: Some(applied),
            } => applied.query.clone(),
            SearchAccepted::Metadata { .. } => self.global_search.last_executed.clone(),
            SearchAccepted::Everything { .. } => unreachable!(),
        };
        Some(match self.global_search.view() {
            GlobalSearchView::Flat | GlobalSearchView::Aggregated => {
                // 集約時はコンテナ数、一覧時はヒット数を件数として表示する。
                let searching = self.global_search.is_searching();
                let n = if self.global_search.aggregate {
                    self.global_search.containers.len()
                } else {
                    // Rated batches reach all_hits only after worker I/O. The stream count is
                    // known on receipt and remains correct through Done while they catch up.
                    self.global_search
                        .all_hits
                        .len()
                        .max(self.global_search.total_valid)
                };
                let n = crate::ui_helpers::format_count(n as u64);
                if query.is_empty() {
                    "🌐 アイテム検索".to_string()
                } else if searching {
                    let scanned =
                        crate::ui_helpers::format_count(self.global_search.total_scanned as u64);
                    if self.global_search.aggregate {
                        let hits =
                            crate::ui_helpers::format_count(self.global_search.total_valid as u64);
                        format!(
                            "🌐 アイテム検索: \"{query}\"  ({n} 件 / 検索中 · ヒット {hits} 件 · {scanned} 件を確認)"
                        )
                    } else {
                        format!(
                            "🌐 アイテム検索: \"{query}\"  ({n} 件 / 検索中 · {scanned} 件を確認)"
                        )
                    }
                } else {
                    format!("🌐 アイテム検索: \"{query}\"  ({n} 件)")
                }
            }
            GlobalSearchView::DrilledInto {
                container_root,
                current_path,
                ..
            } => {
                // container_root までを 1 セグメントで、その下の相対パスを分解して >表示
                let root_name = container_root
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_string)
                    .unwrap_or_else(|| container_root.to_string_lossy().to_string());
                let rel: Vec<String> =
                    if crate::folder_tree::path_eq(&current_path, &container_root) {
                        Vec::new()
                    } else {
                        relative_search_path(&current_path, &container_root)
                            .map(|rel| {
                                rel.components()
                                    .map(|c| c.as_os_str().to_string_lossy().to_string())
                                    .collect()
                            })
                            .unwrap_or_default()
                    };
                let mut segs = vec![root_name];
                segs.extend(rel);
                let suffix = if !query.is_empty() && self.global_search.is_searching() {
                    let hits =
                        crate::ui_helpers::format_count(self.global_search.total_valid as u64);
                    let scanned =
                        crate::ui_helpers::format_count(self.global_search.total_scanned as u64);
                    format!("  ({hits} 件 / 検索中 · {scanned} 件を確認)")
                } else {
                    String::new()
                };
                if query.is_empty() {
                    format!("🌐 アイテム検索 > {}", segs.join(" > "))
                } else {
                    format!(
                        "🌐 アイテム検索: \"{query}\" > {}{suffix}",
                        segs.join(" > ")
                    )
                }
            }
        })
    }

    /// Ctrl+G の空グリッドに出す進捗文言。
    pub(crate) fn global_search_progress_message(&self) -> String {
        format!(
            "検索中… {} 件を確認 (ヒット {} 件)",
            crate::ui_helpers::format_count(self.global_search.total_scanned as u64),
            crate::ui_helpers::format_count(self.global_search.total_valid as u64),
        )
    }

    /// Ctrl+G トップパネルの描画 (既存 render_favsearch_bar と同パターン)。
    pub(crate) fn render_global_search_bar(&mut self, root_ui: &mut egui::Ui) {
        let ctx = &root_ui.ctx().clone();
        if !self.settings.show_toolbar_search_metadata
            && !self.settings.show_toolbar_search_everything
        {
            self.global_search.has_focus = false;
        }
        if !self.global_search.active {
            return;
        }
        if self.global_search.source == SearchSource::Everything {
            self.render_everything_search_bar(root_ui);
            self.show_everything_search_progress(ctx);
            return;
        }
        let running = self.everything_search_progress_visible();
        self.show_everything_search_progress(ctx);
        let enter_pressed = self.dialog_enter_pressed(ctx)
            && crate::keyboard_input::text_input_owns_submit(
                ctx,
                crate::ui_pinned_search::PinnedSearchKind::Metadata.temporary_id(),
            );

        let mut close_requested = false;
        let mut query_changed = false;
        let mut submit_requested = false;
        let mut filter_changed = false;
        let mut sort_changed = false;
        let mut toggle_changed = false;
        let mut open_tag_bridge: Option<String> = None;

        let combo_popup_height = (ctx.content_rect().height() - 96.0).clamp(240.0, 520.0);
        let mut drill_back = false;
        let history_availability =
            self.pinned_search_availability(crate::ui_pinned_search::PinnedSearchKind::Metadata);
        egui::Panel::top("global_search_bar").show(root_ui, |ui| {
            self.gate_main_chrome(ui);
            if running {
                ui.disable();
            }
            ui.add_space(2.0);
            if matches!(
                self.global_search.accepted,
                SearchAccepted::Everything { .. }
            ) {
                ui.label("表示中: Everything の結果。アイテム検索の条件はまだ適用されていません。");
            }
            // 絞り込みビュー中は「← 戻る」+ 現在地を検索バーの **上** の行に表示する
            // (下の検索バーの入力欄位置が他のモードとブレないようにするため)
            if let Some(d) = self.global_search.drill.clone() {
                ui.horizontal(|ui| {
                    if ui
                        .button("←")
                        .on_hover_text("1 段戻る (BS でも可)")
                        .clicked()
                    {
                        drill_back = true;
                    }
                    ui.label(
                        egui::RichText::new(format!("📁 {}", d.current_path.display()))
                            .size(11.0)
                            .color(ui.visuals().weak_text_color()),
                    );
                });
            }
            ui.horizontal_wrapped(|ui| {
                if !crate::ui_pinned_search::PinnedSearchKind::Metadata.pinned(&self.settings) {
                ui.label("アイテム検索:").on_hover_text(
                    self.keymap.metadata_search_description(),
                );
                let focus_requested = self.global_search.focus_request;
                let focus_pending = self.history_input_focus_pending(ctx, crate::ui_pinned_search::PinnedSearchKind::Metadata.temporary_id());
                let history_output = crate::ui_history_field::show_singleline(
                    ui,
                    &mut self.global_search.metadata_draft,
                    Some(&mut self.global_search.focus_request),
                    crate::ui_pinned_search::PinnedSearchKind::Metadata.temporary_id(),
                    self.settings.search_input_history.entries(crate::ui_pinned_search::PinnedSearchKind::Metadata),
                    crate::ui_history_field::HistoryFieldOptions {
                        visible: self.settings.save_search_input_history,
                        availability: history_availability,
                        focus_pending,
                        clear_input: true,
                        ..Default::default()
                    },
                    |edit| {
                        edit.id(crate::ui_pinned_search::PinnedSearchKind::Metadata.temporary_id()).hint_text(
                            r#"画像・PDF・動画をファイル名やメタ情報で検索 (AND / -除外 / "…")"#,
                        )
                        .desired_width(320.0)
                        .min_size(egui::vec2(320.0, 20.0))
                    },
                );
                if history_output.focus_requested {
                    self.claim_pending_text_input_focus(ctx.viewport_id(), crate::ui_pinned_search::PinnedSearchKind::Metadata.temporary_id(), ctx.cumulative_pass_nr());
                }
                let mut output = history_output.text;
                crate::search_request::apply_select_all(ui.ctx(), &self.global_search.metadata_draft, focus_requested, &mut output);
                let menu_changed = crate::ui_helpers::singleline_text_edit_context_menu(
                    ui,
                    &mut output,
                    &mut self.global_search.metadata_draft,
                );
                let picked = match history_output.action {
                    crate::ui_history_field::HistoryFieldAction::Pick(index) => Some(index),
                    crate::ui_history_field::HistoryFieldAction::Delete(index) => {
                        if let Some(query) = self.settings.search_input_history.entries(crate::ui_pinned_search::PinnedSearchKind::Metadata).get(index).cloned() {
                            self.remove_search_input_history_entry(crate::ui_pinned_search::PinnedSearchKind::Metadata, &query);
                        }
                        None
                    }
                    _ => None,
                };
                let deleted = matches!(history_output.action, crate::ui_history_field::HistoryFieldAction::Delete(_));
                if let Some(index) = picked {
                    if let Some(query) = self.settings.search_input_history.entries(crate::ui_pinned_search::PinnedSearchKind::Metadata).get(index).cloned() {
                        self.global_search.metadata_draft = query;
                    }
                }
                let response = output.response;
                self.global_search.has_focus |= response.has_focus();
                if response.changed() || menu_changed {
                    self.release_search_history_departure_hold(crate::ui_pinned_search::PinnedSearchKind::Metadata);
                    query_changed = true;
                }
                if !deleted && !history_output.clear_interacting
                    && (picked.is_some() || matches!(history_output.action, crate::ui_history_field::HistoryFieldAction::Submit) || (response.lost_focus() && enter_pressed)) {
                    submit_requested = true;
                }
                if ui.small_button("閉じる").on_hover_text("検索を閉じる").clicked() {
                    close_requested = true;
                }

                }
                // ── 絞り込みドロップダウン (§19.7) ──
                // お気に入り (auto_index_metadata=true のもののみ候補にする)
                {
                    let current = self.global_search.filters.favorite;
                    let label_for = |opt: Option<Uuid>| -> String {
                        match opt {
                            None => "すべてのお気に入り".to_string(),
                            Some(id) => self
                                .settings
                                .favorite_by_id(id)
                                .map(|f| f.name.clone())
                                .unwrap_or_else(|| "(削除済)".to_string()),
                        }
                    };
                    let mut next = current;
                    let named_combo = egui::ComboBox::from_id_salt("global_search_fav")
                        .selected_text(label_for(current))
                        .width(160.0)
                        .height(combo_popup_height)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut next, None, "すべてのお気に入り");
                            for fav in &self.settings.favorites {
                                if !fav.auto_index_metadata {
                                    continue;
                                }
                                ui.selectable_value(&mut next, Some(fav.id), &fav.name);
                            }
                        });
                    crate::ui_helpers::set_accessibility_label(&named_combo.response, "お気に入り");
                    if next != current {
                        self.global_search.filters.favorite = next;
                        filter_changed = true;
                    }
                }

                // タイプ
                {
                    let current = self.global_search.filters.kind;
                    let label_for = |opt: Option<IndexKind>| -> &'static str {
                        match opt {
                            None => "すべての種類",
                            Some(k) => kind_label(k),
                        }
                    };
                    let mut next = current;
                    let named_combo = egui::ComboBox::from_id_salt("global_search_kind")
                        .selected_text(label_for(current))
                        .width(140.0)
                        .height(combo_popup_height)
                        .show_ui(ui, |ui| {
                            for &choice in KIND_CHOICES {
                                ui.selectable_value(&mut next, choice, label_for(choice));
                            }
                        });
                    crate::ui_helpers::set_accessibility_label(&named_combo.response, "種類");
                    if next != current {
                        self.global_search.filters.kind = next;
                        filter_changed = true;
                    }
                }

                // 検索対象
                {
                    let current = TargetChoice::from_target(&self.global_search.filters.target);
                    let mut next = current;
                    draw_target_combo(ui, &mut next, combo_popup_height);
                    if next != current {
                        self.global_search.filters.target = next.to_target();
                        filter_changed = true;
                    }
                }

                if crate::ui_helpers::or_mode_checkbox(ui, &mut self.global_search.filters.or_mode)
                {
                    filter_changed = true;
                }

                // ── 集約トグル (一覧 ⇄ 集約) ──
                // ドリルイン中は出さない (上の行に「← 戻る」が出る)。
                if self.global_search.drill.is_none() {
                    ui.separator();
                    let agg = self.global_search.aggregate;
                    if ui
                        .selectable_label(agg, "集約")
                        .on_hover_text(
                            "ヒットを親フォルダ単位でまとめて表示します。\n\
                             ヒット数が多いと自動で ON になります。",
                        )
                        .clicked()
                    {
                        self.global_search.aggregate = !agg;
                        // 手動操作なので以降は自動切替しない (§4.3.2 (a))。
                        self.global_search.aggregate_auto = false;
                        toggle_changed = true;
                    }
                }

                // ── ソート切替 ──
                // 一覧 → 集約の自動切替で行の幅が変わらないよう、トップレベルでは
                // 常に場所を確保し、集約ビューで使えるときだけ有効化する。
                if self.global_search.drill.is_none() {
                    ui.separator();
                    ui.label(egui::RichText::new("ソート:").size(11.0).weak());
                    let current = self.global_search.sort_mode;
                    let mut next = current;
                    let sort_enabled =
                        self.global_search.aggregate && !self.global_search.containers.is_empty();
                    let sort_response = ui
                        .add_enabled_ui(sort_enabled, |ui| {
                            egui::ComboBox::from_id_salt("global_search_sort")
                                .selected_text(current.label())
                                .width(90.0)
                                .height(combo_popup_height)
                                .show_ui(ui, |ui| {
                                    for &mode in SORT_MODES {
                                        ui.selectable_value(&mut next, mode, mode.label());
                                    }
                                })
                                .response
                        })
                        .inner;
                    sort_response.on_hover_text(
                        "新しい/古い: コンテナの更新日時順 (初回選択時に\n\
                         fs::metadata を一括取得するので HDD では一瞬固まります)",
                    );
                    if sort_enabled && next != current {
                        self.global_search.sort_mode = next;
                        // アグリゲート view を即時再ソート (mtime 未取得なら
                        // build_aggregated_items 側で populate される)
                        sort_changed = true;
                    }
                }

                if !close_requested && !drill_back {
                    if filter_changed {
                        self.move_grid_cursor(self.selected, crate::app::GridCursorIntent::ExplicitKeep);
                        self.spawn_global_search(ctx);
                    } else if submit_requested {
                        let kind = crate::ui_pinned_search::PinnedSearchKind::Metadata;
                        self.submit_search_input(ctx, kind, kind.temporary_id());
                    } else if query_changed {
                        self.reset_global_search_for_query_change(ctx);
                    }
                }

                // 進捗/結果バッジ。操作群の一番右側に置き、表示テキストの実測幅だけを
                // 確保する。長い警告だけは上限幅で省略し、hover に全文を出す。
                let status = if let Some(msg) = &self.global_search.reject_message {
                    Some((msg.clone(), egui::Color32::from_rgb(200, 120, 40), None))
                } else if self.global_search.is_searching() {
                    Some((
                        format!(
                            "ヒット {} 件（検索中）",
                            crate::ui_helpers::format_count(self.global_search.total_valid as u64)
                        ),
                        egui::Color32::from_rgb(180, 180, 80),
                        Some(format!(
                            "候補 {} 件を確認済み。アドレス欄の件数はヒットを含むコンテナ数です。",
                            crate::ui_helpers::format_count(
                                self.global_search.total_scanned as u64
                            )
                        )),
                    ))
                } else if self.global_search.done && matches!(self.global_search.accepted, SearchAccepted::Metadata { applied: Some(_) }) {
                    let (text, color, hover) = if self.global_search.truncated {
                        let text =
                            format!("ヒット {} 件で打ち切り", self.global_search.total_valid);
                        let hover = format!(
                            "ヒット {} 件で打ち切りました。絞り込みキーワードを追加してください。",
                            self.global_search.total_valid
                        );
                        (text, egui::Color32::from_rgb(200, 140, 40), Some(hover))
                    } else {
                        (
                            format!("ヒット {} 件", self.global_search.total_valid),
                            egui::Color32::from_gray(140),
                            None,
                        )
                    };
                    Some((text, color, hover))
                } else {
                    None
                };
                if let Some((text, color, hover)) = status {
                    ui.separator();
                    draw_global_search_status(ui, text, color, hover);
                }
            });
            if !self.global_search.tag_bridge_suggestions.is_empty() {
                open_tag_bridge = draw_tag_bridge_suggestions(
                    ui,
                    &self.global_search.tag_bridge_suggestions,
                    72.0,
                    &format!("mIV タグは {metadata_key} の全文検索には混ぜません。\n\
                     ここからタグビューを開いて tags.db のタグ付き項目を表示できます。", metadata_key = self.keymap.ui_chord_label(crate::keymap::KeyAction::GlobalMetadataSearch).unwrap_or_else(|| "アイテム検索".to_owned())),
                );
            }
            ui.add_space(2.0);
        });

        if close_requested {
            self.close_global_search();
            return;
        }
        if drill_back {
            // ボタン押下は「1 段上げる」で統一 (BS と同じ UX)。
            self.drill_back_one_level();
        }
        if let Some(tag) = open_tag_bridge {
            self.open_tag_view_for_tag(&tag);
            return;
        }
        if sort_changed {
            // ソート変更はクエリ再実行不要 — items を並べ替えるだけ。
            self.rebuild_items_from_global_search();
        }
        if toggle_changed {
            // 集約トグルの切替は items を作り直すだけ (クエリ再実行不要)。
            self.rebuild_items_from_global_search();
        }
    }

    pub(crate) fn reset_global_search_for_query_change(&mut self, ctx: &egui::Context) {
        if self.tag_view_edit_waits_for_submit() {
            return;
        }
        self.move_grid_cursor(self.selected, crate::app::GridCursorIntent::ExplicitKeep);
        self.global_search.run_sequence = self.global_search.run_sequence.wrapping_add(1);
        self.retire_main_list_requests_for_surface_switch();
        self.global_search.input_quiet =
            Some(crate::search_input_quiet::SearchInputQuietReservation::arm(
                Duration::from_secs_f64(ctx.input(|i| i.time)),
            ));
        // Codex P3 対応: クエリが変わったら drill state を即リセットし、
        // 旧検索の pending / containers / all_hits も直ちに破棄してから空の
        // 一覧ビューとして rebuild する (debounce 完了までの間、旧結果で
        // drill-back 判定が残ったり、旧クエリでの rebuild race が起きないように)。
        // 新クエリなので自動ビュー切替も再有効化する (§4.3.2)。
        self.global_search.drill = None;
        self.global_search.aggregate = false;
        self.global_search.aggregate_auto = true;
        self.global_search.pending = None; // SearchHandle::Drop で cancel
        // **Codex P3-1 対応**: 旧 containers 向けの mtime worker も即 drop。
        // containers は直後に clear するので、worker が SMB 越しに走り続けても
        // 結果適用先が存在しない。新クエリの `ensure_container_mtime_populated`
        // が pending 検出で early-return しないよう、ここでも明示的に外す。
        self.global_search.mtime_lookup_pending = None;
        self.global_search.containers.clear();
        self.global_search.all_hits.clear();
        self.global_search.done = false;
        self.global_search.truncated = false;
        self.global_search.total_valid = 0;
        self.global_search.total_scanned = 0;
        self.global_search.tag_bridge_suggestions.clear();
        // **review #5 対応**: 旧クエリ結果に対する self.selected / scroll_offset_y が
        // 残っていると、poll_global_search_events の guard (selected.is_some()
        // || scroll_offset_y > 0.5) が次フレームで aggregate_auto を false に
        // 落としてしまい、新クエリで 1000+ hit 時の自動切替が発火しない。
        // 旧クエリ結果から作った items は直後の rebuild で全て無効化されるので、
        // selected / scroll もここで「ユーザー未操作」状態へ戻す。
        self.move_grid_cursor(None, crate::app::GridCursorIntent::Automatic);
        self.grid_scroll.set_position(0.0);
        // The retired execution no longer identifies these empty rows. The reservation
        // owns the next acceptance, including editing A -> B -> A before its deadline.
        self.global_search.last_executed.clear();
        self.global_search.metadata_run = MetadataAppliedSpec::default();
        self.global_search.reject_message = None;
        self.restart_search_page_edit_prepare(ctx);
        self.rebuild_items_from_global_search();
        ctx.request_repaint_after(Duration::from_millis(
            crate::search_input_quiet::SEARCH_INPUT_QUIET_MS,
        ));
    }
}

// -----------------------------------------------------------------------
// tests
// -----------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod tests {
    #[test]
    fn non_shuffle_flat_equal_keys_keep_stream_order() {
        let mut state = GlobalSearchState::default();
        for path in ["c:/z/same.jpg", "c:/a/same.jpg"] {
            state.accumulate_hit(&GlobalHit {
                kind: IndexKind::Image,
                path: path.into(),
                score: 1.0,
                mtime: 11,
                file_size: Some(19),
                stars: 0,
            });
        }
        for sort in [
            crate::settings::SortOrder::FileName,
            crate::settings::SortOrder::DateDesc,
            crate::settings::SortOrder::SizeAsc,
        ] {
            let (items, _) = build_flat_items(&state, sort, &[true; 6], 17);
            assert_eq!(
                items,
                vec![
                    GridItem::Image(PathBuf::from("c:/z/same.jpg")),
                    GridItem::Image(PathBuf::from("c:/a/same.jpg"))
                ],
                "{sort:?}"
            );
            state.all_hits.reverse();
            let (items, _) = build_flat_items(&state, sort, &[true; 6], 17);
            assert_eq!(
                items,
                vec![
                    GridItem::Image(PathBuf::from("c:/a/same.jpg")),
                    GridItem::Image(PathBuf::from("c:/z/same.jpg"))
                ],
                "{sort:?}"
            );
            state.all_hits.reverse();
        }
    }

    #[test]
    fn non_shuffle_drilled_equal_keys_keep_stream_metadata_order() {
        let mut state = GlobalSearchState::default();
        for size in [19, 7] {
            state.accumulate_hit(&GlobalHit {
                kind: IndexKind::Image,
                path: "c:/root/same.jpg".into(),
                score: 1.0,
                mtime: 11,
                file_size: Some(size),
                stars: 0,
            });
        }
        for sort in [
            crate::settings::SortOrder::FileName,
            crate::settings::SortOrder::DateDesc,
        ] {
            let (_, metas) =
                build_drilled_items(&state, Path::new("c:/root"), false, sort, &[true; 6], 17);
            assert_eq!(metas, vec![Some((11, 19)), Some((11, 7))], "{sort:?}");
        }
    }

    #[test]
    fn shuffle_search_flat_and_counted_branches_use_same_path_request() {
        let mut state = GlobalSearchState::default();
        for path in ["c:/root/a/a.jpg", "c:/root/b/b.jpg", "c:/root/c/c.jpg"] {
            state.accumulate_hit(&GlobalHit {
                kind: IndexKind::Image,
                path: path.into(),
                score: 1.0,
                mtime: 0,
                file_size: None,
                stars: 0,
            });
        }
        let sort = crate::settings::SortOrder::Shuffle;
        let (branches, _) =
            build_drilled_items(&state, Path::new("c:/root"), false, sort, &[true; 6], 17);
        let request = crate::rating_sort::ListingOrderRequest::Shuffle { seed: 17 };
        let mut expected = vec![
            PathBuf::from("c:/root/a"),
            PathBuf::from("c:/root/b"),
            PathBuf::from("c:/root/c"),
        ];
        expected.sort_by(|a, b| {
            sort.compare_listing_keys(
                &request.row_key(a.file_name().unwrap().to_str().unwrap(), a),
                crate::settings::ListingSortMetadata::new(0, None),
                &request.row_key(b.file_name().unwrap().to_str().unwrap(), b),
                crate::settings::ListingSortMetadata::new(0, None),
            )
            .then_with(|| a.cmp(b))
        });
        assert_eq!(
            branches
                .iter()
                .map(|item| crate::adjustment_db::normalize_path(Path::new(&item.display_path())))
                .collect::<Vec<_>>(),
            expected
                .iter()
                .map(|path| crate::adjustment_db::normalize_path(path))
                .collect::<Vec<_>>()
        );
        let (flat, _) = build_flat_items(&state, sort, &[true; 6], 17);
        state.all_hits.reverse();
        let (reload, _) = build_flat_items(&state, sort, &[true; 6], 17);
        assert_eq!(
            flat.iter().map(GridItem::display_path).collect::<Vec<_>>(),
            reload
                .iter()
                .map(GridItem::display_path)
                .collect::<Vec<_>>()
        );
    }

    use super::*;

    #[test]
    fn tag_bridge_1095_wrapped_rows_and_click_for_both_search_bars() {
        use egui_kittest::kittest::Queryable;

        for indent in [72.0, 44.0] {
            let suggestions: Vec<_> = (1..=10)
                .map(|index| TagBridgeSuggestion {
                    tag: format!("tag{index:02}"),
                    tag_key: format!("tag{index:02}"),
                    count: index,
                })
                .collect();
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(300.0, 400.0))
                .build_ui_state(
                    move |ui, state: &mut (egui::Rect, Option<String>)| {
                        state.0 = ui.available_rect_before_wrap();
                        if let Some(tag) = draw_tag_bridge_suggestions(
                            ui,
                            &suggestions,
                            indent,
                            "tag bridge fixture",
                        ) {
                            state.1 = Some(tag);
                        }
                    },
                    (egui::Rect::NOTHING, None),
                );
            harness.run();
            let mut rects = vec![harness.get_by_label("タグ候補:").rect()];
            rects.extend((1..=10).map(|index| {
                harness
                    .get_by_label(&format!("#tag{index:02} ({index}件)"))
                    .rect()
            }));
            crate::ui_helpers::wrapped_layout_tests::assert_wrapped_rows(
                &rects,
                harness.state().0,
                indent,
            );
            harness.get_by_label("#tag10 (10件)").click();
            harness.run();
            assert_eq!(harness.state().1.as_deref(), Some("tag10"));
        }
    }

    fn stale_context_1321_search_list() -> crate::app::AppTestEnvForTest {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("stale-context-1321-stream");
        std::fs::create_dir(&folder).unwrap();
        let pages = [folder.join("a.png"), folder.join("b.png")];
        for page in &pages {
            image::RgbImage::new(2, 2).save(page).unwrap();
        }
        app.global_search.aggregate_auto = false;
        let ctx = egui::Context::default();
        let stream = section1409_metadata_stream(&mut app, &ctx, "stale context stream");
        // Two batches: the later one must carry the order of the whole list.
        for (count, page) in pages.iter().enumerate() {
            app.global_search.last_sort_at = None;
            stream
                .send(SearchStreamEvent::Batch {
                    hits: vec![caption_book_hit(page, IndexKind::Image, 0)],
                    scanned_candidates: count + 1,
                    valid_hits: count + 1,
                    visibility_notice: None,
                })
                .unwrap();
            section1409_settle_metadata(&mut app, &ctx, |app| app.items.len() == count + 1);
        }
        app
    }

    fn stale_context_1321_layers(name: &str) -> local_adjust_core::LocalAdjustmentLayers {
        local_adjust_core::LocalAdjustmentLayers::new(vec![
            local_adjust_core::LocalAdjustmentLayer::new(
                name,
                local_adjust_core::LocalMask::Full,
                local_adjust_core::LocalEffect::None,
            ),
        ])
    }

    fn stale_context_1321_crop(max_y: f32) -> crate::export_crop::CropSettings {
        crate::export_crop::CropSettings {
            rect: crate::export_crop::CropRect {
                min_x: 0.0,
                min_y: 0.0,
                max_x: 1.0,
                max_y,
            },
            aspect_mode: Default::default(),
            source_size: Some([2, 2]),
        }
    }

    #[test]
    fn stale_context_edit_1321_search_list_receives_accepted_edits() {
        let mut app = stale_context_1321_search_list();
        let (layers, crop) = (stale_context_1321_layers, stale_context_1321_crop);
        for idx in 0..2 {
            let key = app.page_path_key(idx).unwrap();
            assert_eq!(
                app.page_edit_snapshot.as_ref().unwrap().order.key_at(idx),
                Some(key.as_str())
            );
            app.adopt_materialized_local_layers(idx, layers("old"));
            app.export_crop_page_settings.insert(idx, crop(2.0));
            app.export_crop_pages.insert(idx);
            app.publish_accepted_local_page_edits(&HashMap::from([(
                key.clone(),
                layers("pasted"),
            )]));
            app.publish_accepted_crop_page_edits(&key, Some(crop(1.0)));
            assert_eq!(app.local_adjust_page_layers[&idx][0].name, "pasted");
            assert_eq!(app.export_crop_page_settings[&idx], crop(1.0));
        }
    }

    #[test]
    fn stale_context_edit_1321_search_rebuild_after_source_switch_rereads_edits() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = stale_context_1321_search_list();
        let key = app.page_path_key(0).unwrap();
        fn settle(app: &mut App, present: bool) {
            let ctx = egui::Context::default();
            let deadline = Instant::now() + Duration::from_secs(30);
            while app.page_edit_snapshot.is_none() || app.conceal_pages.contains(&0) != present {
                app.poll_page_edit_reconciliation(&ctx);
                assert!(Instant::now() < deadline, "present={present}");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        app.conceal_db
            .as_ref()
            .unwrap()
            .set(&key, &[true; 4], &[], 2, 2)
            .unwrap();
        settle(&mut app, true);
        // The switch retires the prepared projection, but the accepted rows stay and can
        // still be reordered.
        app.switch_search_source(SearchSource::Everything);
        assert!(app.global_search.page_edit_prepare.is_none());
        app.rebuild_items_from_global_search();
        assert_eq!(app.page_path_key(0).as_ref(), Some(&key));
        settle(&mut app, true);
        // Another window removes the edit; this list must notice.
        app.conceal_db.as_ref().unwrap().delete(&key).unwrap();
        settle(&mut app, false);

        // An edit accepted before the read lands neither hides the kept value nor ends the
        // read, whether the row keys or the database are being read at that moment.
        let other = app.page_path_key(1).unwrap();
        let (kept, pasted) = (stale_context_1321_crop(1.0), stale_context_1321_crop(2.0));
        app.export_crop_db
            .as_ref()
            .unwrap()
            .set(&key, kept)
            .unwrap();
        app.publish_accepted_crop_page_edits(&key, Some(kept));
        for (polls, accepted) in [(0, Some(pasted)), (1, None)] {
            app.rebuild_items_from_global_search();
            assert_eq!(app.export_crop_page_settings.get(&0), Some(&kept));
            assert!(app.page_edit_snapshot.is_none());
            for _ in 0..polls {
                app.poll_page_edit_reconciliation(&egui::Context::default());
            }
            let db = app.export_crop_db.as_ref().unwrap();
            match accepted {
                Some(crop) => db.set(&other, crop).unwrap(),
                None => db.remove(&other).unwrap(),
            }
            app.publish_accepted_crop_page_edits(&other, accepted);
            settle(&mut app, false);
            assert_eq!(app.export_crop_page_settings.get(&0), Some(&kept));
            assert_eq!(app.export_crop_page_settings.get(&1).copied(), accepted);
        }

        // Removing a row before the read lands must not end it either.
        app.rebuild_items_from_global_search();
        app.remove_items_batch(&[1]);
        settle(&mut app, false);
        assert_eq!(app.export_crop_page_settings.get(&0), Some(&kept));
        assert_eq!(app.page_edit_snapshot.as_ref().unwrap().order.len(), 1);
    }

    #[test]
    fn stale_context_edit_1321_removed_row_shifts_the_edit_order() {
        let mut app = stale_context_1321_search_list();
        let (layers, crop) = (stale_context_1321_layers, stale_context_1321_crop);
        let order = crate::app::page_edit_snapshot::PageKeyOrder::from_items(&app.items).unwrap();
        app.page_edit_snapshot.as_mut().unwrap().order = Arc::new(order);

        // Later accepted values must follow the surviving row, not its old position.
        let survivors = app.items[1..].to_vec();
        app.remove_items_batch(&[0]);
        assert_eq!(app.items, survivors);
        let key = app.page_path_key(0).unwrap();
        let order = app.page_edit_snapshot.as_ref().unwrap().order.clone();
        assert_eq!(order.len(), 1);
        assert_eq!(order.key_at(0), Some(key.as_str()));
        app.publish_accepted_local_page_edits(&HashMap::from([(key.clone(), layers("after"))]));
        app.publish_accepted_crop_page_edits(&key, Some(crop(2.0)));
        assert_eq!(app.local_adjust_page_layers[&0][0].name, "after");
        assert_eq!(app.export_crop_page_settings[&0], crop(2.0));
    }

    #[test]
    fn page_edit_920_metadata_stream_saves_before_snapshot_check_and_reprepares_badges() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("page-edit-920-stream");
        std::fs::create_dir(&folder).unwrap();
        let old_page = folder.join("b.png");
        let new_page = folder.join("a.png");
        for page in [&old_page, &new_page] {
            image::RgbImage::new(2, 2).save(page).unwrap();
        }
        app.global_search.aggregate_auto = false;
        let ctx = egui::Context::default();
        let stream = section1409_metadata_stream(&mut app, &ctx, "page edit stream");
        let send = |page: &Path, count| {
            stream
                .send(SearchStreamEvent::Batch {
                    hits: vec![caption_book_hit(page, IndexKind::Image, 0)],
                    scanned_candidates: count,
                    valid_hits: count,
                    visibility_notice: None,
                })
                .unwrap();
        };
        send(&old_page, 1);
        section1409_settle_metadata(&mut app, &ctx, |app| {
            app.items == vec![GridItem::Image(old_page.clone())]
        });
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
        app.conceal_mode = true;
        app.conceal_mask_size = [2, 2];
        app.conceal_mask = Some(vec![true, false, true, false]);
        let old_key = app.page_path_key(0).unwrap();
        let generation = app.items_generation;
        app.global_search.last_sort_at = None;
        app.hold_next_search_ready_for_test();
        send(&new_page, 2);
        let deadline = Instant::now() + Duration::from_secs(30);
        while !app.search_ready_is_held_for_test() {
            app.poll_global_search_events(&ctx);
            assert!(Instant::now() < deadline, "streamed Ready was not prepared");
            std::thread::sleep(Duration::from_millis(2));
        }
        let prepare = app.global_search.page_edit_prepare.as_ref().unwrap();
        let Some(SearchPrepareOutput::Ready(wish, prepared)) = &prepare.held_ready_for_test else {
            panic!("expected the production streamed Ready");
        };
        assert_eq!(prepare.desired.as_ref().unwrap().sequence, wish.sequence);
        assert_eq!(prepared.items.len(), 2);
        assert!(prepared.page_edits.projection.conceal.is_empty());
        let before_save = prepared.page_edits.stamp;
        assert!(crate::page_edit_write_epoch::PAGE_EDIT_WRITES.accepts(before_save));
        assert_eq!(app.conceal_db.as_ref().unwrap().dimensions(&old_key), None);
        let stale_rejections = prepare.metrics.stale_rejections;

        app.release_search_ready_for_test();
        app.poll_search_page_edit_prepare(&ctx);

        assert!(!app.conceal_mode);
        assert!(!crate::page_edit_write_epoch::PAGE_EDIT_WRITES.accepts(before_save));
        let (mask, shapes, dimensions) = app
            .conceal_db
            .as_ref()
            .unwrap()
            .get_full_checked(&old_key)
            .unwrap()
            .unwrap();
        assert_eq!(mask, vec![true, false, true, false]);
        assert!(shapes.is_empty());
        assert_eq!(dimensions, [2, 2]);
        assert_eq!(
            app.items_generation, generation,
            "the pre-save Ready must be rejected"
        );
        assert_eq!(app.items, vec![GridItem::Image(old_page.clone())]);
        assert!(app.search_prepare_metrics_for_test().stale_rejections > stale_rejections);

        section1409_settle_metadata(&mut app, &ctx, |app| app.items.len() == 2);
        let old_index = app
            .items
            .iter()
            .position(|item| item == &GridItem::Image(old_page.clone()))
            .unwrap();
        let new_index = app
            .items
            .iter()
            .position(|item| item == &GridItem::Image(new_page.clone()))
            .unwrap();
        assert_eq!(app.fullscreen_idx, Some(old_index));
        assert_eq!(app.conceal_pages, HashSet::from([old_index]));
        assert!(
            app.page_edit_snapshot
                .as_ref()
                .unwrap()
                .conceal
                .contains(&old_key)
        );
        assert_eq!(
            app.conceal_db
                .as_ref()
                .unwrap()
                .dimensions(&app.page_path_key(new_index).unwrap()),
            None
        );
        app.reconcile_page_edit_spread_pivots();
        assert_eq!(app.fullscreen_idx, Some(old_index));
    }

    fn caption_book_hit(path: &Path, kind: IndexKind, stars: u8) -> GlobalHit {
        GlobalHit {
            path: path.to_string_lossy().into_owned(),
            kind,
            score: 1.0,
            mtime: 1,
            file_size: Some(1),
            stars,
        }
    }

    #[test]
    fn thumb_container_icon_kinds_preferences_preserve_everything_results() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = app.tmp.path().join("folder");
        let image = app.tmp.path().join("picture.png");
        std::fs::create_dir(&folder).unwrap();
        image::RgbImage::new(2, 3).save(&image).unwrap();
        let dataset =
            everything_dataset_for_test(vec![GridItem::Folder(folder), GridItem::Image(image)]);
        app.settings.thumb_container_icon_kinds = crate::grid_item::ContainerIconKinds::ALL;
        adopt_everything_for_test(&mut app, &ctx, "picture OR folder", Arc::clone(&dataset));
        for idx in 0..app.items.len() {
            if crate::grid_item::container_icon_only(
                &app.items[idx],
                crate::grid_item::ContainerIconKinds::ALL,
            ) {
                app.thumbnails[idx] = ThumbnailState::NoArt;
            }
        }
        app.selected = Some(1);
        app.grid_scroll.set_position(200.0);
        let items = app.items.clone();
        let scroll = app.grid_scroll.clone();
        let folder = app.current_folder.clone();
        let generation = app.items_generation;
        let surface = app.top_level_grid_view.surface().clone();
        let visibility = app.settings.file_type_visibility.clone();
        app.set_visibility_preferences_for_test(visibility);
        app.pref_state
            .as_mut()
            .unwrap()
            .settings
            .thumb_container_icon_kinds = crate::grid_item::ContainerIconKinds::NONE;
        app.apply_preferences_dialog(&ctx);
        assert_eq!(
            app.settings.thumb_container_icon_kinds,
            crate::grid_item::ContainerIconKinds::NONE
        );
        assert_eq!(app.items, items);
        assert_eq!(app.current_folder, folder);
        assert_eq!(app.items_generation, generation);
        assert_eq!(app.selected, Some(1));
        assert_eq!(app.grid_scroll, scroll);
        assert_eq!(app.top_level_grid_view.surface(), &surface);
        assert_eq!(app.global_search.source, SearchSource::Everything);
        assert_eq!(
            app.global_search.accepted.applied_query(),
            "picture OR folder"
        );
        assert!(matches!(&app.global_search.accepted,
            SearchAccepted::Everything { dataset: accepted, position: EverythingPosition::Root, .. }
                if Arc::ptr_eq(accepted, &dataset)));
        for (item, thumb) in app.items.iter().zip(&app.thumbnails) {
            if crate::grid_item::container_icon_only(
                item,
                crate::grid_item::ContainerIconKinds::ALL,
            ) {
                assert!(matches!(thumb, ThumbnailState::Pending));
            }
        }
    }

    #[test]
    fn acceptance_d_display_spellings_share_container_and_drill_keys() {
        let mut state = GlobalSearchState::default();
        for (path, kind) in [
            ("C:/Shelf/Photo.JPG", IndexKind::Image),
            ("c:/shelf/Other.JPG", IndexKind::Image),
            ("C:/Shelf/Chapter/One.JPG", IndexKind::Image),
            ("c:/shelf/chapter/Two.JPG", IndexKind::Image),
            ("c:/shelf/chapter", IndexKind::Folder),
        ] {
            state.accumulate_hit(&caption_book_hit(Path::new(path), kind, 0));
        }
        assert_eq!(
            state.containers.len(),
            2,
            "identity must ignore display spelling"
        );
        assert_eq!(
            state.containers[&search_path_key(Path::new("c:/shelf"))].path,
            Path::new("C:/Shelf")
        );
        let root = Path::new("c:/SHELF");
        let (rows, _, branches) = build_drilled_items_with_recipe(
            &state,
            root,
            false,
            crate::settings::SortOrder::FileName,
            &[true; 6],
            &Default::default(),
            0,
        );
        assert_eq!(rows.len(), 3, "two images and one search branch");
        assert_eq!(branches.len(), 1);
        assert!(rows.contains(&GridItem::Image("C:/Shelf/Photo.JPG".into())));
        assert!(rows.contains(&GridItem::Image("c:/shelf/Other.JPG".into())));
        let counts = compute_drilled_subfolder_counts(&state, root, false);
        assert_eq!(counts["c:/shelf/chapter"][0], 2);
        let (pages, _) = build_drilled_items(
            &state,
            Path::new("c:/SHELF/CHAPTER"),
            false,
            crate::settings::SortOrder::FileName,
            &[true; 6],
            0,
        );
        assert_eq!(pages.len(), 2);
        assert_eq!(collect_hit_folders_dfs(&state.all_hits, root).len(), 2);
    }

    #[test]
    fn acceptance_d_rows_and_open_dispatch_preserve_result_path_spelling() {
        let root = Path::new("C:/MixedShelf");
        let paths = [
            (root.join("MixedPhoto.JPG"), IndexKind::Image),
            (root.join("MixedFolder"), IndexKind::Folder),
            (root.join("MixedBook.ZIP"), IndexKind::Zip),
        ];
        let mut state = GlobalSearchState::default();
        for (path, kind) in &paths {
            state.accumulate_hit(&caption_book_hit(path, *kind, 0));
        }
        let (flat, _) =
            build_flat_items(&state, crate::settings::SortOrder::FileName, &[true; 6], 0);
        let (drill, _, _) = build_drilled_items_with_recipe(
            &state,
            root,
            false,
            crate::settings::SortOrder::FileName,
            &[true; 6],
            &Default::default(),
            0,
        );
        assert_eq!(flat, drill);
        for (path, _) in &paths {
            assert!(
                flat.iter()
                    .any(|item| item.drag_source_path() == Some(path.as_path()))
            );
        }
        let mut app = crate::app::setup_app_for_test();
        app.items = flat;
        for (path, _) in &paths[1..] {
            let index = app
                .items
                .iter()
                .position(|item| item.drag_source_path() == Some(path.as_path()))
                .unwrap();
            let opened = match app.accept_grid_container_open(&egui::Context::default(), index) {
                Some(crate::ui_main::AddressBarNav::Direct(open, _)) => open,
                Some(
                    crate::ui_main::AddressBarNav::GridVirtual(intent)
                    | crate::ui_main::AddressBarNav::GridFolder(intent),
                ) => intent.path,
                other => panic!("unexpected open route: {other:?}"),
            };
            assert_eq!(opened, *path);
        }
    }

    #[test]
    fn caption_books_use_stored_kind_in_flat_drill_and_aggregate() {
        use crate::archive_converter::ArchiveFormat;
        let mut state = GlobalSearchState::default();
        for (name, kind) in [
            ("album.pdf", IndexKind::Folder),
            ("album.zip", IndexKind::Folder),
            ("book.cbz", IndexKind::Zip),
            ("book.rar", IndexKind::Zip),
            ("book.7z", IndexKind::Zip),
            ("book.lzh", IndexKind::Zip),
            ("page.epub", IndexKind::Pdf),
        ] {
            state.accumulate_hit(&caption_book_hit(
                &Path::new("C:/books").join(name),
                kind,
                0,
            ));
        }
        let (flat, _) =
            build_flat_items(&state, crate::settings::SortOrder::FileName, &[true; 6], 0);
        let (drill, _, branches) = build_drilled_items_with_recipe(
            &state,
            Path::new("C:/books"),
            false,
            crate::settings::SortOrder::FileName,
            &[true; 6],
            &Default::default(),
            0,
        );
        assert_eq!(flat, drill);
        assert!(branches.is_empty());
        assert!(flat.contains(&GridItem::Folder("C:/books/album.pdf".into())));
        assert!(flat.contains(&GridItem::Folder("C:/books/album.zip".into())));
        assert!(flat.contains(&GridItem::ZipFile("C:/books/book.cbz".into())));
        for (name, format) in [
            ("book.rar", ArchiveFormat::Rar),
            ("book.7z", ArchiveFormat::SevenZ),
            ("book.lzh", ArchiveFormat::Lzh),
        ] {
            assert!(flat.contains(&GridItem::ConvertibleArchive {
                path: Path::new("C:/books").join(name),
                format
            }));
        }
        let container = &state.containers[&search_path_key(Path::new("C:/books"))];
        assert_eq!(container.hit_count, 7);
        assert_eq!(
            container.representative.as_ref().unwrap().path,
            PathBuf::from("C:/books/page.epub")
        );
        assert_eq!(container.representative.as_ref().unwrap().pdf_page, Some(0));
        assert_eq!(
            search_scope_kinds(Some(IndexKind::Zip)),
            Some(vec![IndexKind::Zip, IndexKind::Folder])
        );
        assert_eq!(search_scope_kinds(None), None);
    }

    #[test]
    fn direct_hit_thumbnail_stamps_follow_index_in_both_projections() {
        let root = Path::new("C:/caption-stamps");
        let mut state = GlobalSearchState::default();
        for (name, kind, mtime, size) in [
            ("a.rar", IndexKind::Zip, 101, Some(91)),
            ("b.7z", IndexKind::Zip, 102, Some(92)),
            ("c.lzh", IndexKind::Zip, 103, Some(93)),
            ("d.zip", IndexKind::Zip, 104, Some(94)),
            ("folder.epub", IndexKind::Folder, 105, Some(0)),
            ("unknown.7z", IndexKind::Zip, 106, None),
            ("image.jpg", IndexKind::Image, 107, Some(97)),
            ("document.pdf", IndexKind::Pdf, 108, Some(98)),
            ("video.mp4", IndexKind::Video, 109, Some(99)),
            ("audio.flac", IndexKind::Audio, 110, Some(100)),
            ("empty.jpg", IndexKind::Image, 111, Some(0)),
            ("legacy-image.jpg", IndexKind::Image, 112, None),
            ("legacy-video.mp4", IndexKind::Video, 113, None),
            ("legacy-audio.flac", IndexKind::Audio, 114, None),
            ("document.epub", IndexKind::Pdf, 115, Some(4_294_967_296)),
        ] {
            let mut hit = caption_book_hit(&root.join(name), kind, 0);
            hit.mtime = mtime;
            hit.file_size = size;
            state.accumulate_hit(&hit);
        }
        for order in [
            crate::settings::SortOrder::FileNameDesc,
            crate::settings::SortOrder::SizeAsc,
        ] {
            let (flat, flat_metas) = build_flat_items(&state, order, &[true; 6], 0);
            let (drill, drill_metas) =
                build_drilled_items(&state, root, false, order, &[true; 6], 0);
            assert_eq!(flat, drill);
            assert_eq!(flat_metas, drill_metas);
            for (item, meta) in flat.iter().zip(&flat_metas) {
                let hit = state
                    .all_hits
                    .iter()
                    .find(|hit| Path::new(&hit.path) == item.drag_source_path().unwrap())
                    .unwrap();
                let expected = match hit.file_size {
                    Some(size) => Some((hit.mtime, size)),
                    None if matches!(hit.kind, IndexKind::Zip | IndexKind::Folder) => None,
                    None => Some((0, 0)),
                };
                assert_eq!(*meta, expected, "{item:?}");
            }
        }
        let mut child = caption_book_hit(&root.join("folder.epub/page.jpg"), IndexKind::Image, 0);
        child.mtime = 999;
        state.accumulate_hit(&child);
        let (rows, metas, branches) = build_drilled_items_with_recipe(
            &state,
            root,
            false,
            crate::settings::SortOrder::FileName,
            &[true; 6],
            &Default::default(),
            0,
        );
        let idx = rows
            .iter()
            .position(|item| *item == GridItem::Folder(root.join("folder.epub")))
            .unwrap();
        assert!(branches.contains(&root.join("folder.epub")));
        assert_eq!(
            metas[idx],
            Some((0, 0)),
            "the surviving search branch keeps its original policy"
        );
    }

    #[test]
    fn caption_folder_book_is_visible_with_hidden_filename_extension() {
        use crate::file_type_visibility::FileTypeCategory;
        let mut state = GlobalSearchState::default();
        state
            .visibility
            .excluded_categories
            .extend([FileTypeCategory::Zip, FileTypeCategory::Epub]);
        for name in ["album.zip", "album.epub"] {
            state.accumulate_hit(&caption_book_hit(
                &Path::new("C:/books").join(name),
                IndexKind::Folder,
                0,
            ));
        }
        assert_eq!(state.all_hits.len(), 2);
        assert!(
            state.containers[&search_path_key(Path::new("C:/books"))]
                .representative
                .is_none()
        );
    }

    #[test]
    fn caption_folder_direct_hit_yields_to_only_surviving_drill_branch() {
        let root = Path::new("C:/books");
        let folder = root.join("album.pdf");
        let mut state = GlobalSearchState::default();
        state.accumulate_hit(&caption_book_hit(&folder, IndexKind::Folder, 3));
        state.accumulate_hit(&caption_book_hit(
            &folder.join("child.jpg"),
            IndexKind::Image,
            0,
        ));
        let build = |filter| {
            build_drilled_items_with_recipe(
                &state,
                root,
                false,
                crate::settings::SortOrder::FileName,
                filter,
                &Default::default(),
                0,
            )
        };
        let (items, _, branches) = build(&[true; 6]);
        assert_eq!(items, vec![GridItem::Folder(folder.clone())]);
        assert_eq!(branches, HashSet::from([folder.clone()]));
        let (items, _, branches) = build(&[false, false, false, true, false, false]);
        assert_eq!(items, vec![GridItem::Folder(folder)]);
        assert!(
            branches.is_empty(),
            "filtered child must not turn its matching book into a branch"
        );
    }

    #[test]
    fn caption_drill_branch_identity_lives_with_installed_rows() {
        let mut app = crate::app::setup_app_for_test();
        let branch = app.tmp.path().join("branch");
        app.global_search.active = true;
        app.global_search.drill = Some(DrillState {
            container_root: app.tmp.path().to_path_buf(),
            current_path: app.tmp.path().to_path_buf(),
            is_zip: false,
        });
        app.replace_search_view_items_with_ratings(
            vec![GridItem::Folder(branch.clone())],
            vec![None],
            None,
            false,
            None,
            SearchItemsRebuild::Ordinary,
            SearchMetadataInstall::Existing,
            HashSet::from([branch.clone()]),
        );
        assert!(app.global_search_folder_is_branch(&branch));
        app.global_search.reset_for_refresh();
        assert!(
            app.global_search_folder_is_branch(&branch),
            "refresh intent keeps the displayed row identity"
        );
        app.global_search.drill = None;
        assert!(
            app.global_search_folder_is_branch(&branch),
            "exit intent precedes asynchronous row adoption"
        );
        app.replace_search_view_items(vec![GridItem::Folder(branch.clone())], vec![None]);
        assert!(
            !app.global_search_folder_is_branch(&branch),
            "Flat adoption owns an empty branch set"
        );
        app.global_search.drill_branches.insert(branch.clone());
        app.install_new_items(vec![GridItem::Folder(branch.clone())], vec![None]);
        assert!(
            app.global_search.drill_branches.is_empty(),
            "physical install retires old branch identities"
        );
        app.replace_search_view_items_with_ratings(
            vec![GridItem::Folder(branch.clone())],
            vec![None],
            None,
            false,
            None,
            SearchItemsRebuild::Ordinary,
            SearchMetadataInstall::Existing,
            HashSet::from([branch.clone()]),
        );
        assert!(app.global_search_folder_is_branch(&branch));
        app.dismiss_global_search_without_restore();
        assert!(app.global_search.drill_branches.is_empty());
        assert!(!app.global_search.active);
        assert!(!app.items_are_global_search_view);
        assert!(app.global_search.drill.is_none());
        assert_eq!(
            app.items,
            vec![GridItem::Folder(branch.clone())],
            "closing ends the search projection without hiding rows awaiting restoration"
        );
        assert!(!app.global_search_folder_is_branch(&branch));
        assert!(
            matches!(
                app.accept_grid_container_open(&egui::Context::default(), 0),
                Some(crate::ui_main::AddressBarNav::GridFolder(intent)) if intent.path == branch
            ),
            "retained rows remain physically openable after the search ends"
        );
    }

    #[test]
    fn caption_drill_worker_adopts_branch_identity_with_rows() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("caption-worker");
        let branch = root.join("album");
        std::fs::create_dir_all(&branch).unwrap();
        let page = branch.join("page.jpg");
        std::fs::write(&page, b"fixture").unwrap();
        app.global_search.metadata_draft = "test".into();
        app.global_search.aggregate_auto = false;
        app.global_search.drill = Some(DrillState {
            container_root: root.clone(),
            current_path: root,
            is_zip: false,
        });
        let ctx = egui::Context::default();
        app.begin_search_page_edit_prepare_for_test(&ctx);
        let (stream, rx) = crossbeam_channel::unbounded();
        app.global_search.pending = Some(SearchProducer::Metadata(
            crate::indexer_manager::SearchHandle {
                cancel: Arc::new(AtomicBool::new(false)),
                rx,
            },
        ));
        stream
            .send(SearchStreamEvent::Batch {
                hits: vec![
                    caption_book_hit(&branch, IndexKind::Folder, 0),
                    caption_book_hit(&page, IndexKind::Image, 0),
                ],
                scanned_candidates: 2,
                valid_hits: 2,
                visibility_notice: None,
            })
            .unwrap();
        stream
            .send(SearchStreamEvent::Done {
                truncated: false,
                reason: DoneReason::Complete,
            })
            .unwrap();
        section1409_settle_metadata(&mut app, &ctx, |app| {
            app.items == vec![GridItem::Folder(branch.clone())]
                && app.global_search_folder_is_branch(&branch)
        });
        app.drill_back_to_top();
        assert!(
            app.global_search_folder_is_branch(&branch),
            "old displayed rows retain their branch meaning while Flat is preparing"
        );
        section1409_settle_metadata(&mut app, &ctx, |app| {
            app.items.len() == 2 && !app.global_search_folder_is_branch(&branch)
        });
        app.dismiss_global_search_without_restore();
        assert!(app.global_search.drill_branches.is_empty());
    }

    #[test]
    fn caption_search_view_adoption_clears_shared_display() {
        let mut app = crate::app::setup_app_for_test();
        let page = app.tmp.path().join("caption-search.jpg");
        let key = crate::ai_caption_db::CaptionDb::normalize_path(&page);
        app.caption_display.seed_for_test(&key);
        app.caption_display.seed_for_test("d:/other/caption.jpg");
        let epoch = app.caption_display.epoch_for_test();

        app.replace_search_view_items(vec![GridItem::Image(page.clone())], vec![None]);

        assert_eq!(app.items, vec![GridItem::Image(page)]);
        assert!(!app.caption_display.contains_for_test(&key));
        assert!(
            !app.caption_display
                .contains_for_test("d:/other/caption.jpg")
        );
        assert_ne!(app.caption_display.epoch_for_test(), epoch);
    }

    #[test]
    fn grid_scroll_session_search_renews_at_first_rows_and_drill_not_stream_reprojection() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("scroll-search");
        std::fs::create_dir(&folder).unwrap();
        let paths = [folder.join("first.png"), folder.join("second.png")];
        for path in &paths {
            image::RgbImage::new(2, 3).save(path).unwrap();
        }
        app.load_folder_and_finish_for_test(folder.clone());
        app.settle_open_path_classification_for_test();
        app.finish_page_identity_preparation_for_test();
        let physical = app.grid_scroll.session();
        app.open_global_search();
        assert_eq!(
            app.grid_scroll.session(),
            physical,
            "a search request has not adopted rows"
        );
        let ctx = egui::Context::default();
        g1_publish_search_hits(&mut app, &ctx, &paths);
        let root = app.grid_scroll.session();
        assert_ne!(root, physical);
        app.request_search_view_build(None);
        section1409_settle_metadata(&mut app, &ctx, |app| app.items.len() == 2);
        assert_eq!(
            app.grid_scroll.session(),
            root,
            "streaming/sort reprojects the same owner"
        );
        app.drill_into_container(folder, false);
        section1409_settle_metadata(&mut app, &ctx, |app| app.items.len() == 2);
        assert_ne!(
            app.grid_scroll.session(),
            root,
            "root and child have distinct input lifetimes"
        );
    }

    #[test]
    fn section1411_search_recipe_survives_sort_drill_return_and_row_removal() {
        use crate::app::book_materialization::{ExtractedSurface, ProjectionRecipe};
        use crate::app::top_level_grid_view::TopLevelSearchView;
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = app.tmp.path().join("section1411-results");
        std::fs::create_dir(&folder).unwrap();
        let paths = [
            folder.join("a.png"),
            folder.join("b.png"),
            folder.join("c.png"),
        ];
        for path in &paths {
            image::RgbImage::new(2, 3).save(path).unwrap();
        }
        app.settings.auto_fullscreen_image_folders = false;
        app.load_folder_and_finish_for_test(folder.clone());
        app.record_book_resume(2);
        let admitted = app
            .book_resume_writer
            .as_ref()
            .unwrap()
            .watermarks()
            .admitted;
        app.global_search.aggregate = false;
        g1_publish_search_hits(&mut app, &ctx, &paths);
        let recipe =
            ProjectionRecipe::ExtractedResult(ExtractedSurface::Search(TopLevelSearchView::Global));
        assert_eq!(app.projection_recipe, recipe);
        app.settings.sort_order = crate::settings::SortOrder::FileNameDesc;
        app.apply_sort_change_reload();
        section1409_settle_metadata(&mut app, &ctx, |app| {
            app.items.first() == Some(&GridItem::Image(paths[2].clone()))
        });
        assert_eq!(app.projection_recipe, recipe);

        app.global_search.aggregate = true;
        app.rebuild_items_from_global_search();
        section1409_settle_metadata(&mut app, &ctx, |app| {
            matches!(app.items.as_slice(), [GridItem::SearchContainer { .. }])
        });
        assert_eq!(app.projection_recipe, recipe);
        app.drill_into_container(folder, false);
        section1409_settle_metadata(&mut app, &ctx, |app| app.items.len() == 3);
        assert_eq!(app.projection_recipe, recipe);
        app.remove_items_batch(&[1]);
        assert_eq!(app.items.len(), 2);
        assert_eq!(app.projection_recipe, recipe);
        app.record_book_resume(0);
        assert_eq!(
            app.book_resume_writer
                .as_ref()
                .unwrap()
                .watermarks()
                .admitted,
            admitted
        );

        app.drill_back_to_top();
        section1409_settle_metadata(&mut app, &ctx, |app| {
            matches!(app.items.as_slice(), [GridItem::SearchContainer { .. }])
        });
        assert_eq!(app.projection_recipe, recipe);
    }

    /// Keep applied conditions unaccepted while exercising a real RatedBatch and
    /// the existing synchronous projection boundary for the retained partial rows.
    fn section690_streamed_rows_without_applied_conditions(
        app: &mut App,
        ctx: &egui::Context,
        path: &Path,
    ) -> crossbeam_channel::Sender<SearchStreamEvent> {
        let stream = section1409_metadata_stream(app, ctx, "test");
        section1409_settle_metadata(app, ctx, |app| {
            app.items_are_global_search_view && app.items.is_empty()
        });
        app.hold_next_search_ready_for_test();
        stream
            .send(SearchStreamEvent::Batch {
                hits: vec![GlobalHit {
                    kind: IndexKind::Image,
                    path: path.to_string_lossy().into_owned(),
                    score: 1.0,
                    mtime: 0,
                    file_size: Some(0),
                    stars: 0,
                }],
                scanned_candidates: 1,
                valid_hits: 1,
                visibility_notice: None,
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        while app.search_prepare_metrics_for_test().rated_batches != 1 {
            app.poll_global_search_events(ctx);
            assert!(
                Instant::now() < deadline,
                "streamed label RatedBatch missing"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        // The label must explain rows published without an applied spec too.
        // Pause the prepared owner and use the production fallback projection,
        // which installs rows without publishing MetadataAppliedSpec.
        let prepare = app.global_search.page_edit_prepare.take();
        app.rebuild_items_from_global_search();
        app.global_search.page_edit_prepare = prepare;
        app.finish_page_identity_preparation_for_test();
        assert!(!app.global_search.done);
        assert!(app.items_are_global_search_view);
        assert_eq!(app.items, vec![GridItem::Image(path.to_owned())]);
        assert!(matches!(
            app.global_search.accepted,
            SearchAccepted::Metadata { applied: None }
        ));
        stream
    }

    #[test]
    fn global_search_label_streamed_unapplied_rows_survive_everything_switch_without_draft() {
        use crate::ui_pinned_search::PinnedSearchKind as Kind;
        for pinned in [false, true] {
            for aggregate in [false, true] {
                let mut app = crate::app::setup_app_for_test();
                app.settings.show_toolbar_search_metadata = pinned;
                app.settings.show_toolbar_search_everything = pinned;
                let ctx = egui::Context::default();
                ctx.begin_pass(egui::RawInput::default());
                let path = app.tmp.path().join("hit.png");
                image::RgbImage::new(2, 3).save(&path).unwrap();
                let _stream =
                    section690_streamed_rows_without_applied_conditions(&mut app, &ctx, &path);
                if aggregate {
                    let prepare = app.global_search.page_edit_prepare.take();
                    app.global_search.aggregate = true;
                    app.rebuild_items_from_global_search();
                    app.global_search.page_edit_prepare = prepare;
                    app.finish_page_identity_preparation_for_test();
                }
                let items = app.items.clone();
                assert_eq!(
                    app.search_with_text_availability(&ctx, Kind::Everything),
                    Ok(())
                );
                app.open_search_with_text(
                    &ctx,
                    crate::search_request::SearchRequest {
                        target: Kind::Everything,
                        query: "everything draft".into(),
                    },
                );
                assert_eq!(app.global_search.source, SearchSource::Everything);
                assert!(matches!(
                    app.global_search.accepted,
                    SearchAccepted::Metadata { applied: None }
                ));
                assert!(app.items_are_global_search_view);
                assert_eq!(app.items, items);
                assert!(app.global_search.last_executed.is_empty());
                if pinned {
                    assert_eq!(app.global_search.metadata_draft, "test");
                }
                assert_eq!(
                    app.global_search_location_label().as_deref(),
                    Some("🌐 アイテム検索")
                );
                app.update_global_search_address();
                assert_eq!(app.address, "🌐 アイテム検索");
                let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
            }
        }
    }

    #[test]
    fn global_search_label_unapplied_physical_child_keeps_metadata_breadcrumb_on_everything_switch()
    {
        use crate::ui_pinned_search::PinnedSearchKind as Kind;
        for pinned in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            app.settings.show_toolbar_search_metadata = pinned;
            app.settings.show_toolbar_search_everything = pinned;
            let ctx = egui::Context::default();
            ctx.begin_pass(egui::RawInput::default());
            let folder = app.tmp.path().join("fx690");
            std::fs::create_dir(&folder).unwrap();
            let path = folder.join("hit.png");
            image::RgbImage::new(2, 3).save(&path).unwrap();
            let _stream =
                section690_streamed_rows_without_applied_conditions(&mut app, &ctx, &path);
            app.drill_into_container(folder.clone(), false);
            app.advance_drilled_current_path(&folder);
            app.load_folder_and_finish_for_test(folder);
            app.settle_open_path_classification_for_test();
            app.finish_page_identity_preparation_for_test();
            assert!(!app.items_are_global_search_view);
            assert!(app.global_search.drill.is_some());
            assert!(matches!(
                app.global_search.accepted,
                SearchAccepted::Metadata { applied: None }
            ));
            let items = app.items.clone();
            app.open_search_with_text(
                &ctx,
                crate::search_request::SearchRequest {
                    target: Kind::Everything,
                    query: "everything draft".into(),
                },
            );
            assert_eq!(app.global_search.source, SearchSource::Everything);
            assert!(!app.items_are_global_search_view);
            assert!(app.global_search.drill.is_some());
            assert_eq!(app.items, items);
            assert!(app.global_search.last_executed.is_empty());
            if pinned {
                assert_eq!(app.global_search.metadata_draft, "test");
            }
            assert_eq!(
                app.global_search_location_label().as_deref(),
                Some("🌐 アイテム検索 > fx690")
            );
            app.update_global_search_address();
            assert_eq!(app.address, "🌐 アイテム検索 > fx690");
            let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
        }
    }

    fn section1032_ready_indexer(app: &mut crate::app::AppTestEnvForTest) {
        let data = app.tmp.path().join("section1032-index");
        app.indexer_init = crate::app::IndexerInit::Ready(
            crate::indexer_manager::IndexerManager::new_at(
                &data,
                &[],
                crate::settings::IndexerSpeedProfile::default(),
                Arc::clone(&app.activity_gate),
                Vec::new(),
            )
            .unwrap(),
        );
    }

    fn section1032_begin(ctx: &egui::Context, millis: u64, events: Vec<egui::Event>) {
        ctx.begin_pass(egui::RawInput {
            time: Some(millis as f64 / 1000.0),
            events,
            ..Default::default()
        });
    }

    #[test]
    fn section1032_global_quiet_rearms_and_runs_once_for_both_input_surfaces() {
        for pinned in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            app.settings.show_toolbar_search_metadata = pinned;
            section1032_ready_indexer(&mut app);
            app.open_global_search();
            let ctx = egui::Context::default();
            section1032_begin(&ctx, 0, vec![]);
            app.global_search.metadata_draft = "first".into();
            app.reset_global_search_for_query_change(&ctx);
            assert!(app.global_search.is_searching());
            ctx.end_pass().drop_without_applying_deltas();

            section1032_begin(&ctx, 250, vec![]);
            app.global_search.metadata_draft = "final".into();
            app.reset_global_search_for_query_change(&ctx);
            let edited = app.global_search.run_sequence;
            ctx.end_pass().drop_without_applying_deltas();
            section1032_begin(&ctx, 549, vec![]);
            app.poll_global_search_debounce(&ctx);
            assert_eq!(app.global_search.run_sequence, edited);
            assert!(app.global_search.pending.is_none());
            ctx.end_pass().drop_without_applying_deltas();

            section1032_begin(&ctx, 551, vec![]);
            app.poll_global_search_debounce(&ctx);
            assert_eq!(app.global_search.run_sequence, edited.wrapping_add(1));
            assert_eq!(app.global_search.metadata_run.query, "final");
            assert!(matches!(
                app.global_search.pending,
                Some(SearchProducer::Metadata(_))
            ));
            assert!(app.global_search.input_quiet.is_none());
            app.poll_global_search_debounce(&ctx);
            assert_eq!(app.global_search.run_sequence, edited.wrapping_add(1));
            ctx.end_pass().drop_without_applying_deltas();
        }
    }

    #[test]
    #[expect(
        deprecated,
        reason = "egui-winit still emits ImeEvent::Enabled/Disabled; tests mirror real input"
    )]
    fn section1032_global_ime_commit_and_cancel_restart_the_full_quiet_period() {
        for terminal in [
            egui::ImeEvent::Commit("確定".into()),
            egui::ImeEvent::Disabled,
        ] {
            let mut app = crate::app::setup_app_for_test();
            section1032_ready_indexer(&mut app);
            app.open_global_search();
            let ctx = egui::Context::default();
            crate::ime_focus::install_ime_input_policy(&ctx);
            section1032_begin(
                &ctx,
                0,
                vec![
                    egui::Event::Ime(egui::ImeEvent::Enabled),
                    egui::Event::Ime(egui::ImeEvent::Preedit {
                        text: "か".into(),
                        active_range_chars: None,
                    }),
                ],
            );
            app.global_search.metadata_draft = "か".into();
            app.reset_global_search_for_query_change(&ctx);
            app.poll_global_search_debounce(&ctx);
            let edited = app.global_search.run_sequence;
            ctx.end_pass().drop_without_applying_deltas();
            section1032_begin(&ctx, 1000, vec![]);
            app.poll_global_search_debounce(&ctx);
            assert_eq!(app.global_search.run_sequence, edited);
            assert!(app.global_search.pending.is_none());
            ctx.end_pass().drop_without_applying_deltas();

            section1032_begin(&ctx, 1100, vec![egui::Event::Ime(terminal)]);
            app.poll_global_search_debounce(&ctx);
            assert_eq!(app.global_search.run_sequence, edited);
            ctx.end_pass().drop_without_applying_deltas();
            section1032_begin(&ctx, 1399, vec![]);
            app.poll_global_search_debounce(&ctx);
            assert!(app.global_search.pending.is_none());
            ctx.end_pass().drop_without_applying_deltas();
            section1032_begin(&ctx, 1401, vec![]);
            app.poll_global_search_debounce(&ctx);
            assert_eq!(app.global_search.run_sequence, edited.wrapping_add(1));
            assert!(app.global_search.input_quiet.is_none());
            ctx.end_pass().drop_without_applying_deltas();
        }
    }

    #[test]
    fn section1032_global_enter_bypasses_wait_and_prepares_one_run_including_same_query() {
        let mut app = crate::app::setup_app_for_test();
        section1032_ready_indexer(&mut app);
        app.open_global_search();
        let ctx = egui::Context::default();
        section1032_begin(&ctx, 0, vec![]);
        app.global_search.metadata_draft = "accepted".into();
        app.reset_global_search_for_query_change(&ctx);
        let edited = app.global_search.run_sequence;
        let old_prepare = app.search_prepare_cancel_for_test();
        app.submit_global_search(&ctx);
        assert!(old_prepare.load(Ordering::Relaxed));
        assert_eq!(app.global_search.run_sequence, edited.wrapping_add(1));
        assert_eq!(app.global_search.metadata_run.query, "accepted");
        assert!(app.global_search.input_quiet.is_none());
        app.poll_global_search_debounce(&ctx);
        assert_eq!(app.global_search.run_sequence, edited.wrapping_add(1));
        app.submit_global_search(&ctx);
        assert_eq!(app.global_search.run_sequence, edited.wrapping_add(2));
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn section1032_global_startup_enter_keeps_elapsed_reservation_until_ready_once() {
        let mut app = crate::app::setup_app_for_test();
        app.indexer_init = crate::app::IndexerInit::NotStarted;
        app.open_global_search();
        app.global_search.metadata_draft = "accepted".into();
        let ctx = egui::Context::default();
        section1032_begin(&ctx, 500, vec![]);
        let before = app.global_search.run_sequence;
        app.submit_global_search(&ctx);
        assert_eq!(app.global_search.run_sequence, before);
        assert!(matches!(
            app.global_search.input_quiet,
            Some(crate::search_input_quiet::SearchInputQuietReservation::Waiting { deadline })
                if deadline == Duration::from_millis(500)
        ));
        app.poll_global_search_debounce(&ctx);
        assert_eq!(app.global_search.run_sequence, before);
        assert!(app.global_search.page_edit_prepare.is_none());
        ctx.end_pass().drop_without_applying_deltas();
        section1032_begin(&ctx, 800, vec![]);
        app.poll_global_search_debounce(&ctx);
        assert!(matches!(
            app.global_search.input_quiet,
            Some(crate::search_input_quiet::SearchInputQuietReservation::Waiting { deadline })
                if deadline == Duration::from_millis(500)
        ));
        section1032_ready_indexer(&mut app);
        app.poll_global_search_debounce(&ctx);
        assert_eq!(app.global_search.run_sequence, before.wrapping_add(1));
        assert_eq!(app.global_search.metadata_run.query, "accepted");
        assert!(app.global_search.input_quiet.is_none());
        app.poll_global_search_debounce(&ctx);
        assert_eq!(app.global_search.run_sequence, before.wrapping_add(1));
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn section1032_global_viewer_edit_keeps_run_and_results_and_discards_prior_wait() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let _stream = section1409_metadata_stream(&mut app, &ctx, "accepted");
        let hit = GlobalHit {
            kind: IndexKind::Image,
            path: "C:/fixture/accepted.jpg".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 0,
        };
        app.global_search.accumulate_hit(&hit);
        app.items = vec![GridItem::Image(PathBuf::from(&hit.path))];
        app.fullscreen_idx = Some(0);
        assert!(app.tag_view_edit_waits_for_submit());
        let run = app.global_search.run_sequence;
        let prepare = app.search_prepare_cancel_for_test();
        app.global_search.input_quiet = Some(
            crate::search_input_quiet::SearchInputQuietReservation::arm(Duration::ZERO),
        );
        app.global_search.metadata_draft.clear();
        app.reset_global_search_for_query_change(&ctx);
        assert_eq!(app.global_search.run_sequence, run);
        assert_eq!(app.global_search.metadata_run.query, "accepted");
        assert_eq!(app.global_search.all_hits.len(), 1);
        assert!(app.global_search.pending.is_some());
        assert!(!prepare.load(Ordering::Relaxed));
        app.poll_global_search_debounce(&ctx);
        assert!(app.global_search.input_quiet.is_none());
        assert!(app.global_search.is_searching());
        app.fullscreen_idx = None;
        app.poll_global_search_debounce(&ctx);
        assert_eq!(app.global_search.run_sequence, run);
        assert_eq!(app.global_search.all_hits.len(), 1);
    }

    #[test]
    fn section1032_global_stream_and_reprojection_apply_run_conditions_after_draft_changes() {
        for pinned in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            app.settings.show_toolbar_search_metadata = pinned;
            let ctx = egui::Context::default();
            let path = app.tmp.path().join("accepted.png");
            image::RgbImage::new(2, 3).save(&path).unwrap();
            let stream = section1409_metadata_stream(&mut app, &ctx, "accepted");
            let run = app.global_search.metadata_run.clone();
            app.global_search.metadata_draft = "unsubmitted".into();
            app.global_search.filters.or_mode = !run.filters.or_mode;
            stream
                .send(SearchStreamEvent::Batch {
                    hits: vec![caption_book_hit(&path, IndexKind::Image, 0)],
                    scanned_candidates: 1,
                    valid_hits: 1,
                    visibility_notice: None,
                })
                .unwrap();
            stream
                .send(SearchStreamEvent::Done {
                    truncated: false,
                    reason: DoneReason::Complete,
                })
                .unwrap();
            section1409_settle_metadata(&mut app, &ctx, |app| {
                app.items.len() == 1
                    && matches!(
                        &app.global_search.accepted,
                        SearchAccepted::Metadata { applied: Some(applied) } if *applied == run
                    )
            });
            app.global_search.sort_mode = ContainerSortMode::Name;
            app.rebuild_items_from_global_search();
            section1409_settle_metadata(&mut app, &ctx, |app| app.items.len() == 1);
            assert_eq!(app.global_search.metadata_draft, "unsubmitted");
            assert!(matches!(
                &app.global_search.accepted,
                SearchAccepted::Metadata { applied: Some(applied) } if *applied == run
            ));
        }
    }

    #[test]
    fn section1032_global_source_close_and_drill_return_discard_reservations() {
        for action in ["source", "close", "drill_return"] {
            let mut app = crate::app::setup_app_for_test();
            app.open_global_search();
            app.global_search.input_quiet = Some(
                crate::search_input_quiet::SearchInputQuietReservation::arm(Duration::ZERO),
            );
            match action {
                "source" => app.switch_search_source(SearchSource::Everything),
                "close" => {
                    app.dismiss_global_search_without_restore();
                }
                _ => {
                    app.global_search.drill = Some(DrillState {
                        container_root: PathBuf::from("C:/fixture"),
                        current_path: PathBuf::from("C:/fixture/child"),
                        is_zip: false,
                    });
                    app.drill_back_one_level();
                }
            }
            assert!(app.global_search.input_quiet.is_none(), "{action}");
            let run = app.global_search.run_sequence;
            let ctx = egui::Context::default();
            section1032_begin(&ctx, 1000, vec![]);
            app.poll_global_search_debounce(&ctx);
            assert_eq!(app.global_search.run_sequence, run, "{action}");
            ctx.end_pass().drop_without_applying_deltas();
        }
    }

    #[test]
    fn section1032_global_automatic_refresh_preserves_draft_filters_and_reservation() {
        let mut app = crate::app::setup_app_for_test();
        section1032_ready_indexer(&mut app);
        let ctx = egui::Context::default();
        section1032_begin(&ctx, 0, vec![]);
        app.open_global_search();
        app.global_search.metadata_draft = "accepted".into();
        app.submit_global_search(&ctx);
        let run = app.global_search.metadata_run.clone();
        app.global_search.metadata_draft = "unsubmitted".into();
        app.global_search.filters.or_mode = !run.filters.or_mode;
        app.global_search.input_quiet = Some(
            crate::search_input_quiet::SearchInputQuietReservation::arm(Duration::ZERO),
        );
        let reservation = app.global_search.input_quiet;
        let before = app.global_search.run_sequence;
        app.refresh_executed_global_search(&ctx);
        assert_eq!(app.global_search.run_sequence, before.wrapping_add(1));
        assert_eq!(app.global_search.metadata_run, run);
        assert_eq!(app.global_search.metadata_draft, "unsubmitted");
        assert_eq!(app.global_search.filters.or_mode, !run.filters.or_mode);
        assert_eq!(app.global_search.input_quiet, reservation);
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn section1032_global_empty_edit_finishes_without_a_search_producer() {
        let mut app = crate::app::setup_app_for_test();
        section1032_ready_indexer(&mut app);
        app.open_global_search();
        let ctx = egui::Context::default();
        section1032_begin(&ctx, 0, vec![]);
        app.global_search.metadata_draft.clear();
        app.reset_global_search_for_query_change(&ctx);
        assert!(app.global_search.is_searching());
        ctx.end_pass().drop_without_applying_deltas();
        section1032_begin(&ctx, 301, vec![]);
        app.poll_global_search_debounce(&ctx);
        assert!(app.global_search.input_quiet.is_none());
        assert!(app.global_search.pending.is_none());
        assert!(app.global_search.done);
        assert!(!app.global_search.is_searching());
        assert!(app.global_search.metadata_run.query.is_empty());
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn section1032_global_repeated_open_preserves_request_hits_drill_and_reservation() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let _stream = section1409_metadata_stream(&mut app, &ctx, "accepted");
        app.global_search.drill = Some(DrillState {
            container_root: PathBuf::from("C:/fixture"),
            current_path: PathBuf::from("C:/fixture/child"),
            is_zip: false,
        });
        app.global_search.input_quiet = Some(
            crate::search_input_quiet::SearchInputQuietReservation::arm(Duration::ZERO),
        );
        let reservation = app.global_search.input_quiet;
        let run = app.global_search.run_sequence;
        let prepare = app.search_prepare_cancel_for_test();
        let view = app.global_search.view();
        app.toggle_global_search();
        app.open_global_search();
        assert!(app.global_search.active);
        assert!(app.global_search.focus_request);
        assert_eq!(app.global_search.run_sequence, run);
        assert_eq!(app.global_search.input_quiet, reservation);
        assert_eq!(app.global_search.view(), view);
        assert!(app.global_search.pending.is_some());
        assert!(!prepare.load(Ordering::Relaxed));
    }

    #[test]
    fn section1032_global_automatic_refresh_reprojects_everything_without_metadata_execution() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let path = app.tmp.path().join("everything-retained.png");
        image::RgbImage::new(2, 3).save(&path).unwrap();
        let dataset = everything::tests::dataset(vec![GridItem::Image(path)]);
        everything::tests::adopt(&mut app, &ctx, "everything accepted", Arc::clone(&dataset));
        app.global_search.metadata_run.query = "retained metadata".into();
        app.global_search.everything_draft = "everything draft".into();
        let before = app.global_search.run_sequence;
        app.refresh_executed_global_search(&ctx);
        assert_eq!(app.global_search.run_sequence, before);
        assert_eq!(app.global_search.everything_draft, "everything draft");
        assert!(matches!(
            &app.global_search.accepted,
            SearchAccepted::Everything { dataset: accepted, .. }
                if Arc::ptr_eq(accepted, &dataset)
        ));
        assert!(matches!(
            app.global_search
                .page_edit_prepare
                .as_ref()
                .and_then(|p| p.desired.as_ref()),
            Some(SearchViewWish {
                source: SearchProjection::Everything { .. },
                ..
            })
        ));
        assert!(app.global_search.pending.is_none());
    }

    fn section1409_metadata_stream(
        app: &mut App,
        ctx: &egui::Context,
        query: &str,
    ) -> crossbeam_channel::Sender<SearchStreamEvent> {
        app.open_global_search();
        app.global_search.metadata_draft = query.into();
        // This fixture admits a run with a synthetic producer, not a field edit.
        // As in spawn_global_search_with_refresh, capture the accepted conditions
        // before creating the prepare owner and its first projection wish.
        app.retire_main_list_requests_for_surface_switch();
        app.move_grid_cursor(None, crate::app::GridCursorIntent::Automatic);
        app.grid_scroll.set_position(0.0);
        app.retire_search_accepted();
        app.global_search.reset_for_new_query();
        app.global_search.last_executed = query.into();
        app.global_search.metadata_run = MetadataAppliedSpec {
            query: query.into(),
            filters: app.global_search.filters.clone(),
        };
        app.global_search.input_quiet = None;
        app.global_search.visibility = app.settings.file_type_visibility.clone();
        app.global_search.last_sort_at = None;
        assert!(app.restart_search_page_edit_prepare(ctx));
        let (tx, rx) = crossbeam_channel::unbounded();
        app.global_search.pending = Some(SearchProducer::Metadata(SearchHandle {
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
        }));
        app.rebuild_items_from_global_search();
        tx
    }

    fn section1409_settle_metadata(
        app: &mut App,
        ctx: &egui::Context,
        ready: impl Fn(&App) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            app.poll_global_search_events(ctx);
            if ready(app)
                && app
                    .global_search
                    .page_edit_prepare
                    .as_ref()
                    .is_none_or(|prepare| prepare.in_flight.is_none() && prepare.desired.is_none())
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "Metadata projection did not settle: query={} done={} rejected={:?} applied={}",
                app.global_search.metadata_draft,
                app.global_search.done,
                app.global_search.reject_message,
                app.global_search.accepted.applied_query()
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn section1708_metadata_drill_focus_ends_only_after_changed_route_adopts() {
        use crate::ui_pinned_search::PinnedSearchKind as Kind;
        for reject in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            app.active_quick_folder_slot = None;
            app.settings.show_toolbar_search_metadata = true;
            let folder = app.tmp.path().join("focus-drill");
            std::fs::create_dir(&folder).unwrap();
            let paths = [folder.join("first.png"), folder.join("second.png")];
            for path in &paths {
                image::RgbImage::new(2, 3).save(path).unwrap();
            }
            let ctx = egui::Context::default();
            g1_publish_search_hits(&mut app, &ctx, &paths);
            app.finish_page_identity_preparation_for_test();
            app.request_pinned_search_focus(&ctx, Kind::Metadata);
            let pending = app.search_focus_claim_for_test();
            let route = app.facet_navigation.route().clone();
            app.hold_next_search_ready_for_test();
            app.drill_into_container(folder, false);
            assert!(app.global_search.focus_request, "request is not adoption");
            assert_eq!(app.search_focus_claim_for_test(), pending);
            let deadline = Instant::now() + Duration::from_secs(30);
            while !app.search_ready_is_held_for_test() {
                assert!(Instant::now() < deadline, "drill Ready missing");
                app.poll_global_search_events(&ctx);
                std::thread::sleep(Duration::from_millis(2));
            }
            assert_eq!(app.facet_navigation.route(), &route);
            assert!(
                app.global_search.focus_request,
                "held Ready has not adopted"
            );
            if reject {
                app.execute_clear_quick_folder_slots();
            }
            app.release_search_ready_for_test();
            app.poll_global_search_events(&ctx);
            if reject {
                assert_eq!(app.facet_navigation.route(), &route);
                assert!(
                    app.global_search.focus_request,
                    "rejected adoption retains the editor"
                );
                assert_eq!(app.search_focus_claim_for_test(), pending);
                continue;
            }
            section1409_settle_metadata(&mut app, &ctx, |app| {
                app.facet_navigation.route() != &route
            });
            assert!(!app.global_search.focus_request);
            assert!(app.search_focus_claim_for_test().is_none());
            app.request_pinned_search_focus(&ctx, Kind::Metadata);
            let pending = app.search_focus_claim_for_test();
            app.rebuild_items_from_global_search();
            section1409_settle_metadata(&mut app, &ctx, |_| true);
            assert!(
                app.global_search.focus_request,
                "same-route reprojection preserves a new editor"
            );
            assert_eq!(app.search_focus_claim_for_test(), pending);
        }
    }

    #[test]
    fn section1409_metadata_only_validated_results_publish_applied_conditions() {
        use crate::ui_pinned_search::{
            PinnedSearchAction as Action, PinnedSearchKind as Kind, PinnedSearchState as State,
        };
        for outcome in ["unvalidated", "rejected", "zero", "streaming"] {
            let mut app = crate::app::setup_app_for_test();
            app.settings.show_toolbar_search_metadata = true;
            app.settings.show_toolbar_search_everything = true;
            let ctx = egui::Context::default();
            let previous = section1409_metadata_stream(&mut app, &ctx, "previous valid");
            app.hold_next_search_ready_for_test();
            let deadline = Instant::now() + Duration::from_secs(30);
            while !app.search_ready_is_held_for_test() {
                app.poll_search_page_edit_prepare(&ctx);
                assert!(
                    Instant::now() < deadline,
                    "initial unvalidated Ready missing"
                );
                std::thread::sleep(Duration::from_millis(2));
            }
            let prepare = app.global_search.page_edit_prepare.as_ref().unwrap();
            let Some(SearchPrepareOutput::Ready(wish, prepared)) = &prepare.held_ready_for_test
            else {
                panic!("expected the initial unvalidated run projection");
            };
            assert_eq!(wish.query, "previous valid");
            assert_eq!(wish.filters, app.global_search.metadata_run.filters);
            assert_eq!(wish.run_sequence, app.global_search.run_sequence);
            assert_eq!(prepare.desired.as_ref().unwrap().sequence, wish.sequence);
            assert!(prepared.items.is_empty());
            previous
                .send(SearchStreamEvent::Done {
                    truncated: false,
                    reason: DoneReason::Complete,
                })
                .unwrap();
            app.poll_global_search_events(&ctx);
            assert!(
                app.global_search.done,
                "Complete precedes adoption of the initial empty list"
            );
            app.release_search_ready_for_test();
            section1409_settle_metadata(
                &mut app,
                &ctx,
                |app| matches!(&app.global_search.accepted, SearchAccepted::Metadata { applied: Some(spec) } if spec.query == "previous valid"),
            );
            assert_eq!(app.pinned_search_state(Kind::Metadata), State::Applied);

            let query = if outcome == "rejected" {
                "あ"
            } else {
                "new query"
            };
            let stream = section1409_metadata_stream(&mut app, &ctx, query);
            section1409_settle_metadata(&mut app, &ctx, |app| {
                matches!(
                    app.global_search.accepted,
                    SearchAccepted::Metadata { applied: None }
                )
            });
            assert_ne!(app.pinned_search_state(Kind::Metadata), State::Applied);
            match outcome {
                "rejected" => stream
                    .send(SearchStreamEvent::Done {
                        truncated: false,
                        reason: DoneReason::RejectedQuery(
                            crate::global_search::RejectReason::TooShort(vec![query.into()]),
                        ),
                    })
                    .unwrap(),
                "zero" => stream
                    .send(SearchStreamEvent::Done {
                        truncated: false,
                        reason: DoneReason::Complete,
                    })
                    .unwrap(),
                "streaming" => stream
                    .send(SearchStreamEvent::Batch {
                        hits: Vec::new(),
                        scanned_candidates: 0,
                        valid_hits: 0,
                        visibility_notice: None,
                    })
                    .unwrap(),
                _ => {}
            }
            let applied = matches!(outcome, "zero" | "streaming");
            section1409_settle_metadata(&mut app, &ctx, |app| {
                let has_applied = matches!(
                    app.global_search.accepted,
                    SearchAccepted::Metadata { applied: Some(_) }
                );
                has_applied == applied
                    && (outcome != "rejected" || app.global_search.reject_message.is_some())
            });
            assert_eq!(app.applied_owner(), applied.then_some(Kind::Metadata));
            if outcome == "rejected" {
                assert_eq!(app.pinned_search_state(Kind::Metadata), State::Inactive);
                app.update_global_search_address();
                assert!(app.address.contains(query));
                assert!(!app.address.contains("previous valid"));
            }
            if outcome == "zero" {
                assert_eq!(app.pinned_search_state(Kind::Metadata), State::Applied);
            }
            app.ensure_search_session(Kind::Everything);
            assert_eq!(app.applied_owner(), applied.then_some(Kind::Metadata));
            app.handle_pinned_search_actions(&ctx, vec![Action::Clear(Kind::Everything)]);
            assert_eq!(
                app.global_search.active, applied,
                "{outcome}: no return to a rejected/unvalidated query"
            );
            assert_eq!(app.global_search.metadata_draft, query);
            if applied {
                assert_eq!(app.global_search.source, SearchSource::Metadata);
                app.handle_pinned_search_actions(&ctx, vec![Action::Clear(Kind::Metadata)]);
                assert!(!app.global_search.active);
            }
        }
    }

    fn fixture_hit_kind(path: &str) -> IndexKind {
        let path = path
            .split_once(crate::search_norm::ZIP_ENTRY_SEP)
            .map_or(path, |(_, entry)| entry);
        let path = Path::new(path);
        let ext = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if crate::folder_tree::is_paged_document_path(path) {
            IndexKind::Pdf
        } else if crate::folder_tree::is_zip_extension(&ext)
            || crate::archive_converter::ArchiveFormat::from_extension(&ext).is_some()
        {
            IndexKind::Zip
        } else if crate::folder_tree::SUPPORTED_VIDEO_EXTENSIONS.contains(&ext.as_str()) {
            IndexKind::Video
        } else if crate::folder_tree::is_audio_ext(&ext) {
            IndexKind::Audio
        } else {
            IndexKind::Image
        }
    }

    const SEP: char = crate::search_norm::ZIP_ENTRY_SEP;

    pub(crate) fn g1_publish_search_hits(app: &mut App, ctx: &egui::Context, paths: &[PathBuf]) {
        app.open_global_search();
        app.global_search.aggregate_auto = false;
        app.begin_search_page_edit_prepare_for_test(ctx);
        let (stream, rx) = crossbeam_channel::unbounded();
        app.global_search.pending = Some(SearchProducer::Metadata(
            crate::indexer_manager::SearchHandle {
                cancel: Arc::new(AtomicBool::new(false)),
                rx,
            },
        ));
        stream
            .send(SearchStreamEvent::Batch {
                hits: paths
                    .iter()
                    .map(|path| GlobalHit {
                        kind: fixture_hit_kind(&(path.to_string_lossy().into_owned())),
                        path: path.to_string_lossy().into_owned(),
                        score: 1.0,
                        stars: 0,
                        mtime: 0,
                        file_size: Some(0),
                    })
                    .collect(),
                scanned_candidates: paths.len(),
                valid_hits: paths.len(),
                visibility_notice: None,
            })
            .unwrap();
        stream
            .send(SearchStreamEvent::Done {
                truncated: false,
                reason: DoneReason::Complete,
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            app.poll_global_search_events(ctx);
            let prepare = app.global_search.page_edit_prepare.as_ref().unwrap();
            if app.global_search.done
                && app.items.len() == paths.len()
                && prepare.in_flight.is_none()
                && prepare.desired.is_none()
            {
                break;
            }
            assert!(Instant::now() < deadline, "search producer did not settle");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[cfg(windows)]
    #[test]
    fn section1287_search_empty_then_hits_preserves_linked_viewer() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = app.tmp.path().join("section1287");
        std::fs::create_dir(&folder).unwrap();
        let outgoing = folder.join("outgoing.png");
        let paths = [
            folder.join("a.png"),
            folder.join("b.png"),
            folder.join("c.png"),
        ];
        for path in std::iter::once(&outgoing).chain(paths.iter()) {
            image::RgbImage::new(2, 3).save(path).unwrap();
        }
        app.items = vec![GridItem::Image(outgoing)];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.image_metas = vec![None];
        app.visible_indices = vec![0];
        app.current_folder = Some(folder);
        app.fullscreen_idx = Some(0);
        app.selected = Some(0);
        app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
        let owner = app.projected_viewer_context_id_for_test();
        let window_id = 1287;
        app.ensure_mounted_detached_session_binding(window_id);
        app.begin_active_detached_session(window_id, crate::app::DetachedSource::Image);
        assert!(!app.detached_viewer_independent_active);
        let binding = app.locate_window_context(window_id);
        assert!(binding.is_some());

        app.open_global_search();
        app.global_search.aggregate_auto = false;
        app.begin_search_page_edit_prepare_for_test(&ctx);
        let (stream, rx) = crossbeam_channel::unbounded();
        app.global_search.pending = Some(SearchProducer::Metadata(SearchHandle {
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
        }));
        // Do not send any hits until the initial empty Ready has actually adopted.
        // The deadline only detects a stuck worker; it does not order publications.
        section1409_settle_metadata(&mut app, &ctx, |app| {
            app.items_are_global_search_view && app.items.is_empty()
        });
        assert_eq!(app.fullscreen_idx, Some(0));
        assert_eq!(app.projected_viewer_context_id_for_test(), owner);
        assert_eq!(app.locate_window_context(window_id), binding);
        assert_eq!(app.active_detached_session.unwrap().window_id, window_id);

        stream
            .send(SearchStreamEvent::Batch {
                hits: paths
                    .iter()
                    .map(|path| GlobalHit {
                        kind: IndexKind::Image,
                        path: path.to_string_lossy().into_owned(),
                        score: 1.0,
                        stars: 0,
                        mtime: 0,
                        file_size: Some(0),
                    })
                    .collect(),
                scanned_candidates: paths.len(),
                valid_hits: paths.len(),
                visibility_notice: None,
            })
            .unwrap();
        stream
            .send(SearchStreamEvent::Done {
                truncated: false,
                reason: DoneReason::Complete,
            })
            .unwrap();
        section1409_settle_metadata(&mut app, &ctx, |app| {
            app.global_search.done && app.items.len() == paths.len()
        });
        assert_eq!(app.fullscreen_idx, Some(0));
        assert_eq!(
            app.items[app.fullscreen_idx.unwrap()],
            GridItem::Image(paths[0].clone())
        );
        assert_eq!(app.projected_viewer_context_id_for_test(), owner);
        assert_eq!(app.locate_window_context(window_id), binding);
        assert_eq!(app.active_detached_session.unwrap().window_id, window_id);
        assert!(!app.detached_viewer_independent_active);
    }

    #[test]
    fn g1_global_search_producer_new_open_reopen_and_return_preserve_flow_policy() {
        use crate::app::book_materialization::{BookScope, ExtractedSurface, ProjectionRecipe};
        use crate::app::top_level_grid_view::TopLevelSearchView;
        use crate::settings::{ReadingDirection, ReadingFlow, SpreadMode};

        for flow in [ReadingFlow::Paged, ReadingFlow::Vertical] {
            let mut app = crate::app::setup_app_for_test();
            let book = app.tmp.path().join("g1-search-source-book");
            std::fs::create_dir(&book).unwrap();
            let paths = [book.join("01.png"), book.join("02.png")];
            for path in &paths {
                image::RgbImage::new(2, 3).save(path).unwrap();
            }
            app.settings.auto_fullscreen_zip_pdf = true;
            app.settings.auto_fullscreen_image_folders = true;
            app.settings.default_spread_mode = SpreadMode::LtrCover;
            app.settings.default_reading_direction = ReadingDirection::Ltr;
            app.settings.default_reading_flow = ReadingFlow::Horizontal;
            let db_path = app.tmp.path().join("g1-search-spread.db");
            app.spread_db = Ok(crate::spread_db::SpreadDb::open_at(&db_path).unwrap());
            app.spread_db
                .as_ref()
                .unwrap()
                .set_presentation_state(
                    &book,
                    SpreadMode::RtlCover,
                    flow,
                    ReadingDirection::Rtl,
                    (
                        SpreadMode::LtrCover,
                        ReadingFlow::Horizontal,
                        ReadingDirection::Ltr,
                    ),
                )
                .unwrap();
            app.spread_db
                .as_ref()
                .unwrap()
                .set_presentation_state(
                    &crate::app::search_results_synthetic_path(),
                    SpreadMode::RtlCover,
                    ReadingFlow::Horizontal,
                    ReadingDirection::Rtl,
                    (
                        SpreadMode::Single,
                        ReadingFlow::Paged,
                        ReadingDirection::Ltr,
                    ),
                )
                .unwrap();
            app.load_folder_and_finish_for_test(book.clone());
            app.settle_open_path_classification_for_test();
            app.finish_page_identity_preparation_for_test();
            assert_eq!(
                app.projection_recipe,
                ProjectionRecipe::Book(BookScope::ImageFolder(book.clone()))
            );
            let source_items = app.items.clone();
            let source_state = (app.spread_mode, app.reading_direction, app.reading_flow);
            assert_eq!(app.reading_flow, flow);
            let observer = rusqlite::Connection::open(&db_path).unwrap();
            let version: i64 = observer
                .pragma_query_value(None, "data_version", |row| row.get(0))
                .unwrap();
            let ctx = egui::Context::default();
            g1_publish_search_hits(&mut app, &ctx, &paths);
            let recipe = ProjectionRecipe::ExtractedResult(ExtractedSurface::Search(
                TopLevelSearchView::Global,
            ));
            assert_eq!(app.projection_recipe, recipe);
            // HEAD^ used a lightweight items swap, retaining the previous continuous flow.
            assert_eq!(app.reading_flow, flow);
            for idx in [0, 1] {
                app.open_fullscreen(idx, crate::app::HistoryTrigger::UserChosen);
                assert_eq!(app.fullscreen_idx, Some(idx));
                assert_eq!(app.projection_recipe, recipe);
                assert_eq!(app.spread_mode, SpreadMode::Single);
                assert_eq!(app.reading_flow, flow);
                assert_eq!(app.reading_direction, ReadingDirection::Ltr);
                app.apply_fullscreen_spread_mode(&ctx, idx, SpreadMode::RtlCover);
                assert_eq!(app.spread_mode, SpreadMode::Ltr);
                assert_eq!(app.reading_flow, flow);
                app.close_fullscreen();
            }
            app.close_global_search();
            app.settle_open_path_classification_for_test();
            app.finish_history_restore_preparation_for_test();
            assert!(!app.global_search.active);
            assert_eq!(app.current_folder.as_ref(), Some(&book));
            assert_eq!(
                app.projection_recipe,
                ProjectionRecipe::Book(BookScope::ImageFolder(book))
            );
            assert_eq!(app.items, source_items);
            assert_eq!(
                (app.spread_mode, app.reading_direction, app.reading_flow),
                source_state
            );
            assert_eq!(
                observer
                    .pragma_query_value::<i64, _>(None, "data_version", |row| row.get(0))
                    .unwrap(),
                version,
                "search opens and temporary modes must not write spread.db"
            );
        }
    }

    #[test]
    fn g1_global_search_real_producer_classifies_cross_book_and_mixed_results_as_a2() {
        use crate::app::book_materialization::{ExtractedSurface, ProjectionRecipe};
        use crate::app::top_level_grid_view::TopLevelSearchView;
        use crate::settings::{ReadingFlow, SpreadMode};

        for mixed in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let first = app.tmp.path().join("book-a");
            let second = app.tmp.path().join("book-b");
            std::fs::create_dir(&first).unwrap();
            std::fs::create_dir(&second).unwrap();
            let paths = [
                first.join("page.png"),
                second.join(if mixed { "clip.mp4" } else { "page.png" }),
            ];
            app.reading_flow = ReadingFlow::Vertical;
            app.settings.default_spread_mode = SpreadMode::RtlCover;
            let ctx = egui::Context::default();
            g1_publish_search_hits(&mut app, &ctx, &paths);
            assert_eq!(
                app.projection_recipe,
                ProjectionRecipe::ExtractedResult(ExtractedSurface::Search(
                    TopLevelSearchView::Global
                ))
            );
            assert_eq!(app.items.len(), 2);
            assert_eq!(
                app.items
                    .iter()
                    .any(|item| matches!(item, GridItem::Video(_))),
                mixed
            );
            let idx = app
                .items
                .iter()
                .position(|item| matches!(item, GridItem::Image(_)))
                .unwrap();
            app.open_fullscreen(idx, crate::app::HistoryTrigger::UserChosen);
            assert_eq!(app.spread_mode, SpreadMode::Single);
            assert_eq!(app.reading_flow, ReadingFlow::Vertical);
            app.close_fullscreen();
        }
    }

    fn favorite_filter_fixture(id: u128, path: &str, on: bool) -> crate::settings::FavoriteEntry {
        crate::settings::FavoriteEntry {
            cover_auto_crop: Default::default(),
            id: Uuid::from_u128(id),
            name: String::new(),
            path: path.into(),
            auto_index_metadata: on,
            auto_index_structure: false,
            auto_index_thumbs: false,
            idle_prepare_auto_tags: false,
            idle_prepare_captions: false,
            idle_prepare_range: crate::settings::IdlePrepareRange::All,
            auto_index_similar: false,
        }
    }

    #[test]
    fn favorite_filter_clears_off_outer_even_with_enabled_child() {
        let favorites = vec![
            favorite_filter_fixture(1, "c:/photos", false),
            favorite_filter_fixture(2, "c:/photos/inner", true),
            favorite_filter_fixture(3, "c:/other", true),
        ];
        let ownership = crate::metadata_ownership::metadata_ownership(&favorites, &[]);
        let mut selected = Some(favorites[0].id);
        assert_eq!(
            resolve_favorite_filter(&mut selected, &favorites, &ownership),
            vec![favorites[1].id, favorites[2].id]
        );
        assert_eq!(selected, None);
        selected = Some(favorites[1].id);
        assert_eq!(
            resolve_favorite_filter(&mut selected, &favorites, &ownership),
            vec![favorites[1].id]
        );
        assert_eq!(selected, Some(favorites[1].id));
    }

    #[test]
    fn favorite_filter_keeps_on_non_owner_and_clears_deleted_selection() {
        let favorites = vec![
            favorite_filter_fixture(1, "c:/photos", true),
            favorite_filter_fixture(2, "C:/PHOTOS", true),
            favorite_filter_fixture(3, "c:/other", true),
        ];
        let ownership = crate::metadata_ownership::metadata_ownership(&favorites, &[]);
        let mut selected = Some(favorites[1].id);
        assert_eq!(
            resolve_favorite_filter(&mut selected, &favorites, &ownership),
            vec![favorites[0].id]
        );
        assert_eq!(selected, Some(favorites[1].id));
        selected = Some(Uuid::from_u128(99));
        assert_eq!(
            resolve_favorite_filter(&mut selected, &favorites, &ownership),
            vec![favorites[0].id, favorites[2].id]
        );
        assert_eq!(selected, None);
    }

    #[test]
    fn search_membership_keeps_survivor_order_and_appends_candidates() {
        let make = |name: &str| GridItem::Image(PathBuf::from(format!(r"C:\search\{name}.jpg")));
        let mut items = vec![make("a"), make("c"), make("d")];
        let mut metas = vec![Some((1, 1)), Some((2, 2)), Some((3, 3))];
        retain_search_survivor_order_and_append_candidates(
            &mut items,
            &mut metas,
            &[
                make("b").perf_key(),
                make("c").perf_key(),
                make("a").perf_key(),
            ],
        );
        assert_eq!(
            items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["c.jpg", "a.jpg", "d.jpg"]
        );
        assert_eq!(metas, [Some((2, 2)), Some((1, 1)), Some((3, 3))]);
    }

    #[test]
    fn rating_search_complete_read_failure_after_first_chunk_uses_name_fallback() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("r3-search-read-failure");
        let paths = (0..501)
            .map(|index| root.join(format!("{index:03}.jpg")))
            .collect::<Vec<_>>();
        let rated_key = crate::adjustment_db::normalize_path(&paths[499]);
        let bad_key = crate::adjustment_db::normalize_path(&paths[500]);
        app.rating_db
            .as_ref()
            .unwrap()
            .set_user_rating(&rated_key, 5, None)
            .unwrap();
        app.rating_db
            .as_ref()
            .unwrap()
            .set_user_rating(&bad_key, 2, None)
            .unwrap();
        let conn = rusqlite::Connection::open(crate::rating_db::RatingDb::db_path()).unwrap();
        conn.execute(
            "UPDATE ratings SET stars = 'broken' WHERE path = ?1",
            [&bad_key],
        )
        .unwrap();
        let hits = paths
            .iter()
            .map(|path| GlobalHit {
                kind: fixture_hit_kind(&(path.to_string_lossy().into_owned())),
                path: path.to_string_lossy().into_owned(),
                score: 1.0,
                stars: 0,
                mtime: 0,
                file_size: Some(0),
            })
            .collect::<Vec<_>>();
        let spec = crate::rating_sort::RatingSortSpec {
            direction: crate::rating_sort::RatingSortDirection::Desc,
            unrated_position: crate::rating_sort::RatingSortUnratedPosition::BelowAll,
        };
        let mut visibility = crate::file_type_visibility::FileTypeVisibility::default();
        visibility.excluded_extensions.insert("png".into());
        let worker_visibility = visibility.clone();
        let wish = SearchViewWish {
            source: SearchProjection::Metadata,
            visibility,
            adoption: SearchViewAdoption::Reprojection,
            sequence: 1,
            run_sequence: 1,
            query: "test".into(),
            filters: GlobalSearchFilters::default(),
            source_generation: 0,
            context: app.virtual_list_context_id(),
            through_batch: 1,
            view: GlobalSearchView::Flat,
            sort_mode: ContainerSortMode::HitCount,
            order_request: crate::rating_sort::ListingOrderRequest::Rating(spec),
            rating_write_generation: 0,
            rating_preview: Default::default(),
            rating_adoption: crate::rating_membership::RatingAdoptionIntent::Reconcile,
            rating_filter: [true; 6],
            done: true,
            survivor_order: None,
        };
        let (command_tx, command_rx) = mpsc::channel();
        let (output_tx, output_rx) = mpsc::channel();
        let epoch = crate::page_edit_write_epoch::TestEpochScope::capture().unwrap();
        let worker = std::thread::spawn(move || {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::enter(epoch);
            search_prepare_worker(
                command_rx,
                output_tx,
                Arc::new(AtomicBool::new(false)),
                egui::Context::default(),
                crate::app::page_edit_snapshot::PageEditAvailability::default(),
                worker_visibility,
                crate::settings::Settings::default(),
                SearchMetadataResources::default(),
            );
        });
        command_tx
            .send(SearchPrepareCommand::Batch(1, hits))
            .unwrap();
        command_tx
            .send(SearchPrepareCommand::View(wish.clone()))
            .unwrap();
        let mut filtered = wish;
        filtered.sequence = 2;
        filtered.rating_filter = [false; 6];
        filtered.rating_filter[5] = true;
        command_tx
            .send(SearchPrepareCommand::View(filtered))
            .unwrap();
        drop(command_tx);
        worker.join().unwrap();
        let mut rated_batch = None;
        let mut ready = Vec::new();
        for output in output_rx.try_iter() {
            match output {
                SearchPrepareOutput::RatedBatch(_, hits, _) => rated_batch = Some(hits),
                SearchPrepareOutput::Ready(_, prepared) => ready.push(prepared),
                SearchPrepareOutput::Retry(_) => panic!("unexpected retry"),
                SearchPrepareOutput::Failed(_, message) => panic!("{message}"),
                SearchPrepareOutput::EverythingData(_)
                | SearchPrepareOutput::EverythingFailed(_) => {
                    panic!("unexpected Everything output")
                }
            }
        }
        let rated_batch = rated_batch.unwrap();
        assert_eq!(rated_batch[499].stars, 5);
        assert_eq!(rated_batch[500].stars, 0);
        assert_eq!(ready.len(), 2);
        assert!(ready[0].rating_sort_failed);
        assert_eq!(ready[0].items[0].name(), "000.jpg");
        assert!(ready[0].ratings.is_some());
        assert!(ready[0].hit_rating_values.is_some());
        assert!(ready[1].rating_sort_failed);
        assert_eq!(ready[1].items.len(), 1);
        assert_eq!(ready[1].items[0].name(), "499.jpg");
        for prepared in &ready {
            assert!(!prepared.page_identity_index.policy.is_all_visible());
            for (index, item) in prepared.items.iter().enumerate() {
                assert_eq!(
                    prepared
                        .page_identity_index
                        .resolve(&crate::book_resume_db::ReadingPosition {
                            page: 999,
                            identity: crate::book_resume_db::PageIdentity::for_item(item, None),
                        }),
                    crate::app::file_type_resume::PositionResolution::Restored(index)
                );
            }
        }
    }

    #[test]
    fn rating_sort_covers_flat_drilled_folders_and_zip_hits() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let tmp = tempfile::TempDir::new().unwrap();
        let db = crate::rating_db::RatingDb::open_at(tmp.path().join("ratings.db")).unwrap();
        let root = tmp.path().join("search");
        let a = GridItem::Image(root.join("a.jpg"));
        let b = GridItem::Image(root.join("b.jpg"));
        let folder = GridItem::Folder(root.join("folder"));
        let zip = GridItem::ZipImage {
            zip_path: root.join("book.zip"),
            entry_name: "z.jpg".into(),
        };
        let keys = [&a, &b, &folder, &zip].map(|item| search_item_rating_key(item).unwrap());
        db.set_user_rating(&keys[0], 1, None).unwrap();
        db.set_user_rating(&keys[1], 5, None).unwrap();
        db.set_user_rating(&keys[2], 4, None).unwrap();
        db.set_user_rating(&keys[3], 3, None).unwrap();
        let facts = db.get_many_complete(&keys.to_vec(), 4).unwrap();
        let spec = crate::rating_sort::RatingSortSpec {
            direction: crate::rating_sort::RatingSortDirection::Desc,
            unrated_position: Default::default(),
        };
        let mut flat = vec![a.clone(), b.clone()];
        let mut metas = vec![Some((1, 1)), Some((2, 2))];
        sort_search_items_by_rating(&mut flat, &mut metas, &GlobalSearchView::Flat, spec, &facts);
        assert!(matches!(&flat[0], GridItem::Image(path) if path.ends_with("b.jpg")));
        assert_eq!(metas, [Some((2, 2)), Some((1, 1))]);

        let mut drill = vec![a, folder.clone(), b];
        let mut drill_metas = vec![None; 3];
        let drill_view = GlobalSearchView::DrilledInto {
            container_root: root.clone(),
            current_path: root.clone(),
            is_zip: false,
        };
        sort_search_items_by_rating(&mut drill, &mut drill_metas, &drill_view, spec, &facts);
        assert!(matches!(&drill[0], GridItem::Folder(path) if path.ends_with("folder")));
        assert!(matches!(&drill[1], GridItem::Image(path) if path.ends_with("b.jpg")));

        let mut zip_rows = vec![
            zip,
            GridItem::ZipImage {
                zip_path: root.join("book.zip"),
                entry_name: "a.jpg".into(),
            },
        ];
        let second_key = search_item_rating_key(&zip_rows[1]).unwrap();
        let zip_facts = db
            .get_many_complete(&[keys[3].clone(), second_key], 5)
            .unwrap();
        let mut zip_metas = vec![None; 2];
        let zip_view = GlobalSearchView::DrilledInto {
            container_root: root.clone(),
            current_path: root.join("book.zip"),
            is_zip: true,
        };
        sort_search_items_by_rating(&mut zip_rows, &mut zip_metas, &zip_view, spec, &zip_facts);
        assert!(
            matches!(&zip_rows[0], GridItem::ZipImage { entry_name, .. } if entry_name == "z.jpg")
        );
    }

    #[test]
    fn rating_membership_old_ready_after_metadata_undo_cannot_remove_restored_search_row() {
        for order in [
            crate::settings::SortOrder::FileName,
            crate::settings::SortOrder::RatingDesc,
        ] {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let mut app = crate::app::setup_app_for_test();
            let a = app.tmp.path().join("a.jpg");
            let b = app.tmp.path().join("b.jpg");
            std::fs::write(&a, b"a").unwrap();
            std::fs::write(&b, b"b").unwrap();
            let key = crate::adjustment_db::normalize_path(&a);
            app.rating_db
                .as_ref()
                .unwrap()
                .set_user_rating(&key, 3, None)
                .unwrap();
            app.rating_db
                .as_ref()
                .unwrap()
                .set_user_rating(&crate::adjustment_db::normalize_path(&b), 3, None)
                .unwrap();
            app.settings.sort_order = order;
            app.settings.rating_filter = [false, false, false, true, false, false];
            app.global_search.aggregate_auto = false;
            let ctx = egui::Context::default();
            app.begin_search_page_edit_prepare_for_test(&ctx);
            let prepare = app.global_search.page_edit_prepare.as_mut().unwrap();
            prepare.raw_batch_sequence = 1;
            prepare
                .tx
                .send(SearchPrepareCommand::Batch(
                    1,
                    [&a, &b]
                        .map(|path| GlobalHit {
                            kind: fixture_hit_kind(&(path.to_string_lossy().into_owned())),
                            path: path.to_string_lossy().into_owned(),
                            score: 1.0,
                            stars: 0,
                            mtime: 0,
                            file_size: Some(1),
                        })
                        .to_vec(),
                ))
                .unwrap();
            app.global_search.done = true;
            app.request_search_view_build(None);
            let deadline = Instant::now() + Duration::from_secs(30);
            while app.items.len() != 2 {
                app.poll_search_page_edit_prepare(&ctx);
                assert!(Instant::now() < deadline, "initial search Ready missing");
                std::thread::sleep(Duration::from_millis(2));
            }
            app.hold_next_search_ready_for_test();
            let a_idx = app
                .items
                .iter()
                .position(|item| item == &GridItem::Image(a.clone()))
                .unwrap();
            assert!(app.set_rating(a_idx, 0));
            assert_eq!(app.meta_undo.undo_len(), 1);
            let deadline = Instant::now() + Duration::from_secs(30);
            while !app.search_ready_is_held_for_test() {
                app.poll_search_page_edit_prepare(&ctx);
                assert!(Instant::now() < deadline, "excluded search Ready missing");
                std::thread::sleep(Duration::from_millis(2));
            }
            let held = app.global_search.page_edit_prepare.as_ref().unwrap();
            let Some(SearchPrepareOutput::Ready(_, prepared)) = &held.held_ready_for_test else {
                panic!("no Ready");
            };
            assert_eq!(prepared.items, vec![GridItem::Image(b.clone())]);
            let removed_generation = app.rating_session_write_generation;
            app.apply_meta_undo();
            assert_eq!(app.rating_db.as_ref().unwrap().get(&key), 3);
            assert!(app.rating_session_write_generation > removed_generation);
            assert_eq!(app.meta_undo.undo_len(), 0);
            assert_eq!(app.meta_undo.redo_len(), 1);
            let old_items = app.items.clone();
            let old_selected = app.selected;
            app.release_search_ready_for_test();
            app.poll_search_page_edit_prepare(&ctx);
            assert_eq!(app.items, old_items);
            assert_eq!(app.selected, old_selected);
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                app.poll_search_page_edit_prepare(&ctx);
                let prepare = app.global_search.page_edit_prepare.as_ref().unwrap();
                if prepare.in_flight.is_none() && prepare.desired.is_none() {
                    break;
                }
                assert!(Instant::now() < deadline, "restored search Ready missing");
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(app.items.contains(&GridItem::Image(a)));
            assert!(app.search_prepare_metrics_for_test().stale_rejections > 0);
        }
    }

    #[test]
    fn rating_membership_ring_recipe_keeps_only_preview_leaves_and_new_hits_live() {
        let root = PathBuf::from("C:/ring-stream");
        let hit = |name: &str, stars| GlobalHit {
            kind: IndexKind::Image,
            path: root
                .join(format!("{name}.jpg"))
                .to_string_lossy()
                .into_owned(),
            score: 1.0,
            stars,
            mtime: 0,
            file_size: Some(1),
        };
        let a = hit("a", 3);
        let mut state = GlobalSearchState::default();
        state.accumulate_hit(&a);
        state.accumulate_hit(&hit("b", 3));
        state.accumulate_hit(&hit("c", 0));
        let filter = [false, false, false, true, false, false];
        let (items, _) = build_flat_items_with_recipe(
            &state,
            crate::settings::SortOrder::FileName,
            &filter,
            &Default::default(),
            0,
        );
        assert_eq!(
            items.len(),
            2,
            "unmodified ring must adopt matching independent hits"
        );
        let recipe = crate::rating_membership::RatingPreviewRecipe {
            entries: vec![crate::rating_membership::RatingPreviewLeave {
                key: hit_rating_key(&a.path),
                item: GridItem::Image(PathBuf::from(&a.path)),
                before: 3,
                after: 0,
                write_generation: 1,
            }],
        };
        state.all_hits[0].stars = 0;
        state.accumulate_hit(&hit("d", 3));
        state.accumulate_hit(&hit("e", 0));
        let (items, _) = build_flat_items_with_recipe(
            &state,
            crate::settings::SortOrder::FileName,
            &filter,
            &recipe,
            0,
        );
        assert_eq!(items.len(), 3);
        assert_eq!(items[0], GridItem::Image(PathBuf::from(&a.path)));
        let counts = compute_drilled_subfolder_counts(&state, root.parent().unwrap(), false);
        let key = crate::adjustment_db::normalize_path(&root);
        assert_eq!(
            counts[&key][0], 3,
            "held row has its true latest star value"
        );
        assert_eq!(counts[&key][3], 2);
        let (closed, _) =
            build_flat_items(&state, crate::settings::SortOrder::FileName, &filter, 0);
        assert_eq!(closed.len(), 2);
        assert!(!closed.contains(&GridItem::Image(PathBuf::from(&a.path))));
        let (drilled, _, _) = build_drilled_items_with_recipe(
            &state,
            &root,
            false,
            crate::settings::SortOrder::FileName,
            &filter,
            &recipe,
            0,
        );
        assert_eq!(drilled, items);
    }

    #[test]
    fn rating_membership_ring_stream_adopts_new_hits_before_close_with_and_without_preview() {
        for (preview, drilled) in [(false, false), (true, false), (false, true), (true, true)] {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let mut app = crate::app::setup_app_for_test();
            let parent = app.tmp.path().join("ring-stream");
            std::fs::create_dir(&parent).unwrap();
            let paths = ["a", "b", "c", "d"].map(|name| parent.join(format!("{name}.jpg")));
            for (index, path) in paths.iter().enumerate() {
                std::fs::write(path, b"image").unwrap();
                let stars = if index < 3 { 3 } else { 0 };
                app.rating_db
                    .as_ref()
                    .unwrap()
                    .set_user_rating(&crate::adjustment_db::normalize_path(path), stars, None)
                    .unwrap();
            }
            app.settings.rating_filter = [false, false, false, true, false, false];
            app.global_search.aggregate_auto = false;
            let ctx = egui::Context::default();
            app.begin_search_page_edit_prepare_for_test(&ctx);
            if drilled {
                app.global_search.drill = Some(DrillState {
                    container_root: parent.clone(),
                    current_path: parent.clone(),
                    is_zip: false,
                });
            }
            let (stream, rx) = crossbeam_channel::unbounded();
            app.global_search.pending = Some(
                crate::indexer_manager::SearchHandle {
                    cancel: Arc::new(AtomicBool::new(false)),
                    rx,
                }
                .into(),
            );
            let send = |indices: &[usize], valid: usize| {
                stream
                    .send(SearchStreamEvent::Batch {
                        hits: indices
                            .iter()
                            .map(|&index| GlobalHit {
                                kind: fixture_hit_kind(
                                    &(paths[index].to_string_lossy().into_owned()),
                                ),
                                path: paths[index].to_string_lossy().into_owned(),
                                score: 1.0,
                                stars: 0,
                                mtime: 0,
                                file_size: Some(1),
                            })
                            .collect(),
                        scanned_candidates: valid,
                        valid_hits: valid,
                        visibility_notice: None,
                    })
                    .unwrap();
            };
            let settle = |app: &mut App, count: usize| {
                let deadline = Instant::now() + Duration::from_secs(30);
                loop {
                    app.poll_global_search_events(&ctx);
                    let prepare = app.global_search.page_edit_prepare.as_ref().unwrap();
                    if app.global_search.all_hits.len() == count
                        && prepare.in_flight.is_none()
                        && prepare.desired.is_none()
                    {
                        break;
                    }
                    assert!(
                        Instant::now() < deadline,
                        "ring streaming prepare did not settle"
                    );
                    std::thread::sleep(Duration::from_millis(2));
                }
            };
            send(
                if preview { &[0, 1] } else { &[0] },
                if preview { 2 } else { 1 },
            );
            app.poll_global_search_events(&ctx);
            app.request_search_view_build(None);
            settle(&mut app, if preview { 2 } else { 1 });
            let a = app
                .items
                .iter()
                .position(|item| item == &GridItem::Image(paths[0].clone()))
                .unwrap();
            app.selected = Some(a);
            app.fullscreen_idx = Some(a);
            app.grid_click_selection_anchor = Some(crate::app::GridClickSelectionAnchor::new(
                a,
                app.items_generation,
            ));
            let mut picker = app.build_ring_picker_state(
                crate::ring_shortcut::RingShortcutContext::ImageFullscreen,
            );
            if preview {
                picker
                    .dirty_rows
                    .push(crate::ring_shortcut::RingPickerRowId::ItemRating);
                picker.item_rating = 0;
            }
            app.ring_picker = Some(Box::new(picker.clone()));
            if preview {
                app.preview_picker_item_rating(&picker, 0);
            }
            let generation = app.rating_session_write_generation;
            // A real streamed batch/Ready is adopted while the ring stays open.
            send(
                if preview { &[2, 3] } else { &[1, 3] },
                if preview { 4 } else { 3 },
            );
            app.poll_global_search_events(&ctx);
            app.request_search_view_build(None);
            settle(&mut app, if preview { 4 } else { 3 });
            assert!(app.ring_picker.is_some());
            assert_eq!(
                matches!(
                    app.global_search.view(),
                    GlobalSearchView::DrilledInto { .. }
                ),
                drilled
            );
            assert_eq!(app.items.len(), if preview { 3 } else { 2 });
            assert_eq!(app.visible_indices.len(), if preview { 3 } else { 2 });
            assert_eq!(
                app.fullscreen_idx.and_then(|idx| app.items.get(idx)),
                Some(&GridItem::Image(paths[0].clone()))
            );
            let counts =
                compute_drilled_subfolder_counts(&app.global_search, app.tmp.path(), false);
            let counts = counts[&crate::adjustment_db::normalize_path(&parent)];
            assert_eq!(
                (counts[0], counts[3]),
                if preview { (2, 2) } else { (1, 2) }
            );
            app.commit_ring_picker(&ctx);
            settle(&mut app, if preview { 4 } else { 3 });
            assert!(app.ring_picker.is_none());
            assert_eq!(app.items.len(), 2);
            assert_eq!(app.rating_session_write_generation, generation);
            assert_eq!(app.meta_undo.undo_len(), usize::from(preview));
            if preview {
                assert_ne!(
                    app.fullscreen_idx.and_then(|idx| app.items.get(idx)),
                    Some(&GridItem::Image(paths[0].clone()))
                );
            }
        }
    }

    #[test]
    fn rating_membership_details_stream_sort_and_old_recipe_ready_close_once() {
        for drilled in [false, true] {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let mut app = crate::app::setup_app_for_test();
            let root = app.tmp.path().join("details-ring-stream");
            let branch = root.join("branch");
            std::fs::create_dir_all(&branch).unwrap();
            let paths = ["a", "b", "c", "d", "e", "f", "branch/g", "branch/h"]
                .map(|name| root.join(format!("{name}.jpg")));
            let sizes = [30, 10, 20, 5, 15, 2, 12, 1];
            for (index, path) in paths.iter().enumerate() {
                std::fs::write(path, b"image").unwrap();
                app.rating_db
                    .as_ref()
                    .unwrap()
                    .set_user_rating(
                        &crate::adjustment_db::normalize_path(path),
                        if [0, 1, 2, 4, 6].contains(&index) {
                            3
                        } else {
                            0
                        },
                        None,
                    )
                    .unwrap();
            }
            app.settings.rating_filter = [false, false, false, true, false, false];
            app.settings.sort_order = crate::settings::SortOrder::FileName;
            app.settings.grid_view_mode = crate::settings::GridViewMode::Details;
            app.settings.details_sort_key = crate::settings::DetailsSortKey::Name;
            app.settings.details_sort_ascending = false;
            app.global_search.aggregate_auto = false;
            let ctx = egui::Context::default();
            app.begin_search_page_edit_prepare_for_test(&ctx);
            if drilled {
                app.global_search.drill = Some(DrillState {
                    container_root: root.clone(),
                    current_path: root.clone(),
                    is_zip: false,
                });
            }
            let (stream, rx) = crossbeam_channel::unbounded();
            app.global_search.pending = Some(
                crate::indexer_manager::SearchHandle {
                    cancel: Arc::new(AtomicBool::new(false)),
                    rx,
                }
                .into(),
            );
            let send = |indices: &[usize], valid| {
                stream
                    .send(SearchStreamEvent::Batch {
                        hits: indices
                            .iter()
                            .map(|&index| GlobalHit {
                                kind: fixture_hit_kind(
                                    &(paths[index].to_string_lossy().into_owned()),
                                ),
                                path: paths[index].to_string_lossy().into_owned(),
                                score: 1.0,
                                stars: 0,
                                mtime: 0,
                                file_size: Some(sizes[index]),
                            })
                            .collect(),
                        scanned_candidates: valid,
                        valid_hits: valid,
                        visibility_notice: None,
                    })
                    .unwrap();
            };
            let settle = |app: &mut App, count| {
                let deadline = Instant::now() + Duration::from_secs(30);
                loop {
                    app.poll_global_search_events(&ctx);
                    let prepare = app.global_search.page_edit_prepare.as_ref().unwrap();
                    if app.global_search.all_hits.len() == count
                        && prepare.in_flight.is_none()
                        && prepare.desired.is_none()
                    {
                        break;
                    }
                    assert!(
                        Instant::now() < deadline,
                        "Details ring stream did not settle"
                    );
                    std::thread::sleep(Duration::from_millis(2));
                }
            };
            let names = |app: &App| {
                app.items
                    .iter()
                    .map(|item| item.name().into_owned())
                    .collect::<Vec<_>>()
            };
            let reading_pages = |app: &App| {
                app.current_reader_order()
                    .iter()
                    .filter_map(|&idx| {
                        app.items[idx]
                            .has_page_data()
                            .then(|| app.items[idx].name().into_owned())
                    })
                    .collect::<Vec<_>>()
            };
            let anchor = |app: &App| {
                app.fullscreen_idx
                    .and_then(|idx| app.items.get(idx))
                    .cloned()
            };
            send(&[0, 1], 2);
            app.poll_global_search_events(&ctx);
            app.request_search_view_build(None);
            settle(&mut app, 2);
            assert_eq!(names(&app), ["a.jpg", "b.jpg"]);
            assert_eq!(
                app.details_order,
                [1, 0],
                "Details order is not canonical slot order"
            );
            let a_idx = 0;
            app.selected = Some(a_idx);
            app.fullscreen_idx = Some(a_idx);
            app.grid_click_selection_anchor = Some(crate::app::GridClickSelectionAnchor::new(
                a_idx,
                app.items_generation,
            ));
            let mut picker = app.build_ring_picker_state(
                crate::ring_shortcut::RingShortcutContext::ImageFullscreen,
            );
            picker
                .dirty_rows
                .push(crate::ring_shortcut::RingPickerRowId::ItemRating);
            picker.item_rating = 0;
            app.ring_picker = Some(Box::new(picker.clone()));
            app.preview_picker_item_rating(&picker, 0);
            let write_generation = app.rating_session_write_generation;

            send(&[2, 3], 4);
            app.poll_global_search_events(&ctx);
            app.request_search_view_build(None);
            settle(&mut app, 4);
            assert_eq!(names(&app), ["a.jpg", "b.jpg", "c.jpg"]);
            assert_eq!(reading_pages(&app), ["c.jpg", "b.jpg", "a.jpg"]);
            assert_eq!(anchor(&app), Some(GridItem::Image(paths[0].clone())));
            assert!(app.ring_picker.is_some());

            app.settings.sort_order = crate::settings::SortOrder::SizeDesc;
            app.rebuild_items_from_global_search();
            settle(&mut app, 4);
            assert_eq!(names(&app), ["a.jpg", "c.jpg", "b.jpg"]);
            assert_eq!(reading_pages(&app), ["c.jpg", "b.jpg", "a.jpg"]);
            assert_eq!(app.details_order, [1, 2, 0]);
            assert_eq!(anchor(&app), Some(GridItem::Image(paths[0].clone())));

            send(&[4, 5, 6, 7], 8);
            app.poll_global_search_events(&ctx);
            app.request_search_view_build(None);
            settle(&mut app, 8);
            assert!(app.ring_picker.is_some());
            assert_eq!(app.items.len(), 5);
            assert_eq!(app.visible_indices.len(), if drilled { 4 } else { 5 });
            assert_eq!(app.global_search.total_valid, 8);
            assert_eq!(anchor(&app), Some(GridItem::Image(paths[0].clone())));
            assert_eq!(
                app.selected.and_then(|idx| app.items.get(idx)),
                Some(&GridItem::Image(paths[0].clone()))
            );
            let shift = app
                .grid_click_selection_anchor
                .unwrap()
                .index_for_generation(app.items_generation)
                .unwrap();
            assert_eq!(app.items[shift], GridItem::Image(paths[0].clone()));
            assert_eq!(
                reading_pages(&app),
                if drilled {
                    vec!["e.jpg", "c.jpg", "b.jpg", "a.jpg"]
                } else {
                    vec!["g.jpg", "e.jpg", "c.jpg", "b.jpg", "a.jpg"]
                }
            );
            let a_idx = app
                .items
                .iter()
                .position(|item| item == &GridItem::Image(paths[0].clone()))
                .unwrap();
            assert_eq!(app.rating_cache[&a_idx], 0, "held page displays real stars");
            let counts =
                compute_drilled_subfolder_counts(&app.global_search, app.tmp.path(), false);
            let counts = counts[&crate::adjustment_db::normalize_path(&root)];
            assert_eq!(
                (counts[0], counts[3]),
                (4, 4),
                "true hit buckets include nested entrants once"
            );
            if drilled {
                assert_eq!(
                    app.search_drilled_folder_counts
                        [&crate::adjustment_db::normalize_path(&branch)],
                    [1, 0, 0, 1, 0, 0]
                );
                assert!(app.items.contains(&GridItem::Folder(branch.clone())));
                let branch_idx = app
                    .items
                    .iter()
                    .position(|item| item == &GridItem::Folder(branch.clone()))
                    .unwrap();
                assert!(
                    !app.visible_indices.contains(&branch_idx),
                    "unrated container keeps its released strict rating predicate"
                );
            }

            app.hold_next_search_ready_for_test();
            app.rebuild_items_from_global_search();
            let deadline = Instant::now() + Duration::from_secs(30);
            while !app.search_ready_is_held_for_test() {
                app.poll_global_search_events(&ctx);
                assert!(Instant::now() < deadline, "old recipe Ready missing");
                std::thread::sleep(Duration::from_millis(2));
            }
            let prepare = app.global_search.page_edit_prepare.as_ref().unwrap();
            let Some(SearchPrepareOutput::Ready(wish, held)) = &prepare.held_ready_for_test else {
                panic!("held Ready missing");
            };
            assert_eq!(wish.rating_preview.entries.len(), 1);
            assert!(held.items.contains(&GridItem::Image(paths[0].clone())));
            let stale_before = app.search_prepare_metrics_for_test().stale_rejections;
            app.commit_ring_picker(&ctx);
            assert!(app.ring_picker.is_none());
            assert_eq!(
                app.rating_session_write_generation, write_generation,
                "close does not repeat successful preview write"
            );
            assert_eq!(app.meta_undo.undo_len(), 1);
            assert_eq!(
                anchor(&app),
                Some(GridItem::Image(paths[1].clone())),
                "nearest old Details predecessor wins"
            );
            let landing_generation = app.items_generation;
            app.release_search_ready_for_test();
            settle(&mut app, 8);
            assert_eq!(
                app.items_generation,
                landing_generation.wrapping_add(1),
                "old recipe cannot cause an extra adoption"
            );
            assert!(app.search_prepare_metrics_for_test().stale_rejections > stale_before);
            assert!(!app.items.contains(&GridItem::Image(paths[0].clone())));
            assert_eq!(app.items.len(), 4);
            assert_eq!(app.visible_indices.len(), if drilled { 3 } else { 4 });
            assert_eq!(
                app.items
                    .iter()
                    .map(GridItem::perf_key)
                    .collect::<HashSet<_>>()
                    .len(),
                4
            );
            for index in [1, 2, 4] {
                assert!(app.items.contains(&GridItem::Image(paths[index].clone())));
            }
            assert_eq!(
                anchor(&app),
                Some(GridItem::Image(paths[1].clone())),
                "latest Ready keeps the one terminal landing"
            );
            assert_eq!(app.meta_undo.undo_len(), 1);
            assert_eq!(app.global_search.all_hits.len(), 8);
            assert_eq!(app.search_prepare_metrics_for_test().rated_batches, 3);
            if drilled {
                assert_eq!(
                    app.search_drilled_folder_counts
                        [&crate::adjustment_db::normalize_path(&branch)],
                    [1, 0, 0, 1, 0, 0]
                );
            }
        }
    }

    #[test]
    fn rating_membership_worker_overlay_survives_late_batch_and_old_command() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("late.jpg");
        let key = crate::adjustment_db::normalize_path(&path);
        app.rating_db
            .as_ref()
            .unwrap()
            .set_user_rating(&key, 0, None)
            .unwrap();
        let (command_tx, command_rx) = mpsc::channel();
        let (output_tx, output_rx) = mpsc::channel();
        command_tx
            .send(SearchPrepareCommand::RatingWrites {
                updates: vec![(key.clone(), 3)],
                through_generation: 2,
            })
            .unwrap();
        command_tx
            .send(SearchPrepareCommand::Batch(
                1,
                vec![GlobalHit {
                    kind: fixture_hit_kind(&(path.to_string_lossy().into_owned())),
                    path: path.to_string_lossy().into_owned(),
                    score: 1.0,
                    stars: 0,
                    mtime: 0,
                    file_size: None,
                }],
            ))
            .unwrap();
        command_tx
            .send(SearchPrepareCommand::RatingWrites {
                updates: vec![(key.clone(), 0)],
                through_generation: 1,
            })
            .unwrap();
        command_tx
            .send(SearchPrepareCommand::View(SearchViewWish {
                source: SearchProjection::Metadata,
                adoption: SearchViewAdoption::Reprojection,
                sequence: 1,
                run_sequence: 1,
                query: "test".into(),
                filters: Default::default(),
                visibility: Default::default(),
                source_generation: 0,
                context: app.virtual_list_context_id(),
                through_batch: 1,
                view: GlobalSearchView::Flat,
                sort_mode: ContainerSortMode::HitCount,
                order_request: crate::rating_sort::ListingOrderRequest::Standard(
                    crate::settings::SortOrder::FileName,
                ),
                rating_write_generation: 2,
                rating_preview: Default::default(),
                rating_adoption: crate::rating_membership::RatingAdoptionIntent::Reconcile,
                rating_filter: [false, false, false, true, false, false],
                done: true,
                survivor_order: None,
            }))
            .unwrap();
        drop(command_tx);
        search_prepare_worker(
            command_rx,
            output_tx,
            Arc::new(AtomicBool::new(false)),
            egui::Context::default(),
            Default::default(),
            Default::default(),
            Default::default(),
            SearchMetadataResources::default(),
        );
        let batch = output_rx.recv().unwrap();
        let SearchPrepareOutput::RatedBatch(_, hits, provenance) = batch else {
            panic!("expected batch");
        };
        assert_eq!(hits[0].stars, 3);
        assert!(provenance.accepts(2));
        let SearchPrepareOutput::Ready(_, prepared) = output_rx.recv().unwrap() else {
            panic!("expected Ready");
        };
        assert_eq!(prepared.items, vec![GridItem::Image(path)]);
        assert!(prepared.rating_provenance.accepts(2));
        assert_eq!(prepared.hit_rating_values.unwrap()[&key], 3);
    }

    #[test]
    fn search_ready_after_clear_quick_slots_preserves_media_sources_and_loaded_thumbnail() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let parent = app.tmp.path().join("search-source-adoption");
        std::fs::create_dir(&parent).unwrap();
        let audio = parent.join("song.flac");
        let old_cover = parent.join("song.png");
        let new_cover = parent.join("song.jpg");
        std::fs::write(&audio, b"audio").unwrap();
        std::fs::write(&old_cover, b"old cover").unwrap();
        app.settings.skip_image_if_video_exists = true;
        app.settings.video_thumb_use_sidecar_image = true;
        app.global_search.aggregate_auto = false;
        let ctx = egui::Context::default();
        app.begin_search_page_edit_prepare_for_test(&ctx);
        let (stream, rx) = crossbeam_channel::unbounded();
        app.global_search.pending = Some(
            crate::indexer_manager::SearchHandle {
                cancel: Arc::new(AtomicBool::new(false)),
                rx,
            }
            .into(),
        );
        stream
            .send(SearchStreamEvent::Batch {
                hits: vec![GlobalHit {
                    kind: fixture_hit_kind(&(audio.to_string_lossy().into_owned())),
                    path: audio.to_string_lossy().into_owned(),
                    score: 1.0,
                    stars: 0,
                    mtime: 0,
                    file_size: Some(0),
                }],
                scanned_candidates: 1,
                valid_hits: 1,
                visibility_notice: None,
            })
            .unwrap();
        stream
            .send(SearchStreamEvent::Done {
                truncated: false,
                reason: DoneReason::Complete,
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            app.poll_global_search_events(&ctx);
            let prepare = app.global_search.page_edit_prepare.as_ref().unwrap();
            if app.items.len() == 1 && prepare.in_flight.is_none() && prepare.desired.is_none() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "initial search projection never settled"
            );
            std::thread::yield_now();
        }
        assert!(matches!(&app.items[0], GridItem::Audio(path) if path == &audio));
        let key = crate::path_key::normalize_keep_drive(&audio);
        assert_eq!(app.video_thumb_overrides.get(&key), Some(&old_cover));
        app.thumbnails[0] = make_loaded_state();
        let texture = match &app.thumbnails[0] {
            ThumbnailState::Loaded { tex, .. } => tex.id(),
            _ => unreachable!(),
        };
        let counts = HashMap::from([("unchanged-counts".to_owned(), [1, 2, 3, 4, 5, 6])]);
        app.search_drilled_folder_counts = counts.clone();
        std::fs::remove_file(&old_cover).unwrap();
        std::fs::write(&new_cover, b"new cover").unwrap();
        app.hold_next_search_ready_for_test();
        app.rebuild_items_from_global_search();
        while !app.search_ready_is_held_for_test() {
            app.poll_global_search_events(&ctx);
            assert!(
                Instant::now() < deadline,
                "changed-source projection was not held"
            );
            std::thread::yield_now();
        }
        let prepare = app.global_search.page_edit_prepare.as_ref().unwrap();
        let Some(SearchPrepareOutput::Ready(wish, prepared)) = &prepare.held_ready_for_test else {
            panic!("real worker did not publish Ready");
        };
        assert_eq!(prepared.video_thumb_overrides.get(&key), Some(&new_cover));
        assert!(matches!(wish.adoption, SearchViewAdoption::Main { .. }));
        let generation = app.items_generation;
        let cancel = app.cancel_token.clone();
        // The production clear preserves the visible list but retires the captured switch epoch.
        app.execute_clear_quick_folder_slots();
        app.release_search_ready_for_test();
        app.poll_global_search_events(&ctx);
        assert_eq!(app.items_generation, generation);
        assert!(Arc::ptr_eq(&app.cancel_token, &cancel));
        assert_eq!(app.video_thumb_overrides.get(&key), Some(&old_cover));
        assert!(matches!(
            &app.thumbnails[0],
            ThumbnailState::Loaded { tex, .. } if tex.id() == texture
        ));
        assert_eq!(app.search_drilled_folder_counts, counts);
        // A new request captures the cleared slot's owner and must still adopt the changed source.
        app.rebuild_items_from_global_search();
        while app.items_generation == generation {
            app.poll_global_search_events(&ctx);
            assert!(Instant::now() < deadline, "fresh projection did not adopt");
            std::thread::yield_now();
        }
        assert_eq!(app.video_thumb_overrides.get(&key), Some(&new_cover));
        assert!(matches!(app.thumbnails[0], ThumbnailState::Pending));
        assert!(app.search_drilled_folder_counts.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn ten_thousand_result_stream_prepare_acceptance_has_bounded_cost() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        app.begin_search_page_edit_prepare_for_test(&ctx);
        app.global_search.aggregate_auto = false;
        let (stream, rx) = crossbeam_channel::unbounded();
        app.global_search.pending = Some(
            crate::indexer_manager::SearchHandle {
                cancel: Arc::new(AtomicBool::new(false)),
                rx,
            }
            .into(),
        );
        let started = Instant::now();
        for batch in 0..20 {
            let hits = (batch * 500..(batch + 1) * 500)
                .map(|index| GlobalHit {
                    kind: fixture_hit_kind(&(format!("C:/search/{index:05}.png"))),
                    path: format!("C:/search/{index:05}.png"),
                    score: 1.0,
                    stars: 0,
                    mtime: 0,
                    file_size: Some(0),
                })
                .collect();
            stream
                .send(SearchStreamEvent::Batch {
                    hits,
                    scanned_candidates: (batch + 1) * 500,
                    valid_hits: (batch + 1) * 500,
                    visibility_notice: None,
                })
                .unwrap();
        }
        stream
            .send(SearchStreamEvent::Done {
                truncated: false,
                reason: DoneReason::Complete,
            })
            .unwrap();
        while app.items.len() != 10_000 && started.elapsed() < Duration::from_secs(30) {
            app.poll_global_search_events(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        let initial = app.search_prepare_metrics_for_test();
        assert_eq!(app.items.len(), 10_000);
        assert_eq!(initial.rated_batches, 20, "FIFO lost a stream batch");
        assert_eq!(initial.looked_up_keys, 10_000);
        assert!(initial.lookup_passes <= 21);
        let accepted_generation = app.items_generation;
        app.hold_next_search_ready_for_test();
        app.settings.sort_order = crate::settings::SortOrder::FileNameDesc;
        app.rebuild_items_from_global_search();
        while !app.search_ready_is_held_for_test() && started.elapsed() < Duration::from_secs(30) {
            app.poll_global_search_events(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(app.search_ready_is_held_for_test());
        app.settings.sort_order = crate::settings::SortOrder::FileName;
        app.rebuild_items_from_global_search();
        app.release_search_ready_for_test();
        while app.items_generation == accepted_generation
            && started.elapsed() < Duration::from_secs(30)
        {
            app.poll_global_search_events(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        let final_metrics = app.search_prepare_metrics_for_test();
        eprintln!(
            "10,000-hit stream: batches={}, lookup_passes={}, looked_up_keys={}, stale={}, ui_accept={:.1}ms, end_to_end={:.1}ms",
            final_metrics.rated_batches,
            final_metrics.lookup_passes,
            final_metrics.looked_up_keys,
            final_metrics.stale_rejections,
            final_metrics.ui_accept_ms,
            started.elapsed().as_secs_f64() * 1000.0,
        );
        assert!(app.items_generation > accepted_generation);
        assert_eq!(
            final_metrics.looked_up_keys, 10_000,
            "sort re-queried old keys"
        );
        assert_eq!(final_metrics.lookup_passes, initial.lookup_passes);
        assert!(final_metrics.stale_rejections >= 1);
        assert!(final_metrics.ui_accept_ms < 5_000.0);
    }

    #[cfg(windows)]
    #[test]
    fn audit_ten_thousand_result_stream_with_foreign_page_edit_writer() {
        let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
        let writer = std::thread::spawn(move || {
            let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let _guard = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin();
            entered_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        });
        entered_rx.recv().unwrap();
        let result = std::panic::catch_unwind(
            ten_thousand_result_stream_prepare_acceptance_has_bounded_cost,
        );
        release_tx.send(()).unwrap();
        writer.join().unwrap();
        if let Err(panic) = result {
            std::panic::resume_unwind(panic);
        }
    }

    fn zip_hit(zip: &str, entry: &str) -> String {
        format!("{zip}{SEP}{entry}")
    }

    fn temp_tags_db() -> (tempfile::TempDir, crate::tags_db::TagsDb) {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::tags_db::TagsDb::open_at(&dir.path().join("tags.db")).unwrap();
        (dir, db)
    }

    #[test]
    fn tag_bridge_suggests_plain_and_hash_queries() {
        let (_dir, mut db) = temp_tags_db();
        db.set_item_tags("c:/cat.jpg", ["cat"], crate::tags_db::source::EDIT)
            .unwrap();
        db.set_item_tags("c:/cat2.jpg", ["#ＣＡＴ"], crate::tags_db::source::EDIT)
            .unwrap();
        db.set_item_tags("c:/catnap.jpg", ["catnap"], crate::tags_db::source::EDIT)
            .unwrap();

        let plain = tag_bridge_suggestions_for_query(&db, "cat", 3);
        assert_eq!(plain.len(), 1, "完全一致は prefix sibling を混ぜない");
        assert_eq!(plain[0].tag_key, "cat");
        assert_eq!(plain[0].count, 2);

        let hashed = tag_bridge_suggestions_for_query(&db, "#cat", 3);
        assert_eq!(hashed, plain);
    }

    #[test]
    fn tag_bridge_uses_prefix_when_exact_is_missing_and_ignores_excludes() {
        let (_dir, mut db) = temp_tags_db();
        db.set_item_tags("c:/cat.jpg", ["cat"], crate::tags_db::source::EDIT)
            .unwrap();
        db.set_item_tags("c:/catnap.jpg", ["catnap"], crate::tags_db::source::EDIT)
            .unwrap();

        let prefix = tag_bridge_suggestions_for_query(&db, "ca", 3);
        let keys: HashSet<_> = prefix.iter().map(|s| s.tag_key.as_str()).collect();
        assert_eq!(keys.len(), 2);
        assert!(keys.contains("cat"));
        assert!(keys.contains("catnap"));

        assert!(tag_bridge_suggestions_for_query(&db, "-cat", 3).is_empty());
    }

    #[test]
    fn parent_container_parses_zip_entries() {
        let (p, k) = parent_container(&zip_hit("c:/photos/album.zip", "subdir/img.jpg"));
        assert_eq!(p, PathBuf::from("c:/photos/album.zip"));
        assert_eq!(k, SearchContainerKind::Zip);
    }

    #[test]
    fn parent_container_parses_normal_files() {
        let (p, k) = parent_container("c:/photos/sunset/IMG.jpg");
        assert_eq!(p, PathBuf::from("c:/photos/sunset"));
        assert_eq!(k, SearchContainerKind::Folder);
    }

    /// 回帰: ファイル名にリテラル `!` を含む通常ファイル (Eagle が生成する
    /// `...-!fav_loli_A-....png` のような名前) を ZIP エントリと誤判定しない。
    /// 新 separator (U+001F) は通常ファイル名に現れないので `!` は関与しない。
    #[test]
    fn parent_container_handles_bang_in_filename() {
        let (p, k) =
            parent_container("g:/photos/20230418_推し/20230416_181414-1024x1536-!fav_loli_A-8.png");
        assert_eq!(p, PathBuf::from("g:/photos/20230418_推し"));
        assert_eq!(k, SearchContainerKind::Folder);
    }

    /// Codex P2 指摘 (解消): 親ディレクトリや ZIP 名に `!` を含むパスでも、
    /// separator が U+001F になったので単純な split_once で正しく分割される。
    /// 旧実装の `.zip!` 境界スキャンは不要になった。
    #[test]
    fn split_zip_hit_path_tolerates_bang_in_any_component() {
        // 親 dir / ZIP 名 / entry 内のどこに `!` があっても影響しない
        assert_eq!(
            split_zip_hit_path(&zip_hit("c:/a!/book.zip", "entry.jpg")),
            Some(("c:/a!/book.zip", "entry.jpg"))
        );
        assert_eq!(
            split_zip_hit_path(&zip_hit("c:/a/book!.zip", "entry.jpg")),
            Some(("c:/a/book!.zip", "entry.jpg"))
        );
        assert_eq!(
            split_zip_hit_path(&zip_hit("c:/a/book.zip", "sub!dir/img.jpg")),
            Some(("c:/a/book.zip", "sub!dir/img.jpg"))
        );
        // `!` 入り通常ファイル名は separator を含まないので ZIP 扱いされない
        assert_eq!(split_zip_hit_path("c:/a/book.zip!cover.jpg"), None);
        assert_eq!(split_zip_hit_path("c:/a/img-!name.png"), None);
    }

    #[test]
    fn accumulate_aggregates_by_container() {
        let mut state = GlobalSearchState::default();
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("c:/a/b/1.jpg")),
            path: "c:/a/b/1.jpg".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 0,
        });
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("c:/a/b/2.jpg")),
            path: "c:/a/b/2.jpg".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 0,
        });
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("c:/a/c/1.jpg")),
            path: "c:/a/c/1.jpg".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 0,
        });
        assert_eq!(state.containers.len(), 2);
        let b = state
            .containers
            .get(&PathBuf::from("c:/a/b"))
            .expect("c:/a/b bucket");
        assert_eq!(b.hit_count, 2);
    }

    #[test]
    fn sorted_containers_orders_by_hit_count_desc() {
        let mut map = HashMap::new();
        map.insert(
            PathBuf::from("c:/low"),
            ContainerHit {
                path: "c:/low".into(),
                kind: SearchContainerKind::Folder,
                hit_count: 2,
                representative: None,
                mtime: None,
            },
        );
        map.insert(
            PathBuf::from("c:/high"),
            ContainerHit {
                path: "c:/high".into(),
                kind: SearchContainerKind::Folder,
                hit_count: 10,
                representative: None,
                mtime: None,
            },
        );
        map.insert(
            PathBuf::from("c:/mid"),
            ContainerHit {
                path: "c:/mid".into(),
                kind: SearchContainerKind::Folder,
                hit_count: 5,
                representative: None,
                mtime: None,
            },
        );
        let v = sort_containers_with_mode(&map, ContainerSortMode::HitCount);
        assert_eq!(v[0].path, PathBuf::from("c:/high"));
        assert_eq!(v[1].path, PathBuf::from("c:/mid"));
        assert_eq!(v[2].path, PathBuf::from("c:/low"));
    }

    #[test]
    fn drill_state_transitions_roundtrip() {
        let mut state = GlobalSearchState::default();
        // 既定は一覧ビュー (§4.3.2)
        assert_eq!(state.view(), GlobalSearchView::Flat);
        state.drill = Some(DrillState {
            container_root: PathBuf::from("c:/photos"),
            current_path: PathBuf::from("c:/photos"),
            is_zip: false,
        });
        assert!(matches!(state.view(), GlobalSearchView::DrilledInto { .. }));
        // クエリリセットで drill state もリセットされる契約
        state.reset_for_new_query();
        assert_eq!(state.view(), GlobalSearchView::Flat);
    }

    #[test]
    fn release_checks_search_metadata_results_settled_without_prepare_requires_done() {
        let mut state = GlobalSearchState::default();
        assert!(!state.metadata_results_settled());
        state.done = true;
        assert!(state.metadata_results_settled());
        // Delivery completion does not claim a successful/untruncated search.
        state.truncated = true;
        state.reject_message = Some("rejected".into());
        assert!(state.metadata_results_settled());
    }

    #[test]
    fn release_checks_search_metadata_results_settled_waits_for_rated_batches_not_view() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut state = GlobalSearchState::default();
        state.hold_metadata_rated_batch_for_test(Vec::new());
        assert!(!state.metadata_results_settled());
        state.done = true;
        assert!(!state.metadata_results_settled());
        state
            .page_edit_prepare
            .as_mut()
            .unwrap()
            .rated_batch_sequence = 1;
        assert!(state.metadata_results_settled());
        state.page_edit_prepare.as_mut().unwrap().in_flight = Some(7);
        assert!(state.metadata_results_settled());
        state.done = false;
        assert!(!state.metadata_results_settled());
    }

    #[test]
    fn release_checks_search_reconcile_waits_for_rated_batches() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut state = GlobalSearchState::default();
        state.drill = Some(DrillState {
            container_root: PathBuf::from("C:/gone"),
            current_path: PathBuf::from("C:/gone"),
            is_zip: false,
        });
        state.hold_metadata_rated_batch_for_test(Vec::new());
        state.done = true;
        assert!(!state.reconcile_completed_drill());
        assert!(state.drill.is_some());
        state
            .page_edit_prepare
            .as_mut()
            .unwrap()
            .rated_batch_sequence = 1;
        assert!(state.reconcile_completed_drill());
        assert!(state.drill.is_none());
    }

    #[test]
    fn section1353_search_refresh_keeps_drill_until_complete_untruncated_results() {
        let root = PathBuf::from("C:/photos");
        let current = root.join("A/sub");
        let mut state = GlobalSearchState::default();
        state.drill = Some(DrillState {
            container_root: root.clone(),
            current_path: current.clone(),
            is_zip: false,
        });
        state.aggregate = true;
        state.aggregate_auto = false;
        state.reset_for_refresh();
        assert!(state.aggregate);
        assert!(!state.aggregate_auto);
        state.all_hits.push(GlobalHit {
            kind: fixture_hit_kind(&(root.join("B/early.jpg").to_string_lossy().into_owned())),
            path: root.join("B/early.jpg").to_string_lossy().into_owned(),
            score: 1.0,
            stars: 0,
            mtime: 0,
            file_size: Some(0),
        });
        assert!(!state.reconcile_completed_drill());
        assert_eq!(state.drill.as_ref().unwrap().current_path, current);
        state.done = true;
        state.truncated = true;
        assert!(!state.reconcile_completed_drill());
        state.truncated = false;
        state.reject_message = Some("failed".into());
        assert!(!state.reconcile_completed_drill());
        state.reject_message = None;
        assert!(state.reconcile_completed_drill());
        assert_eq!(state.drill.as_ref().unwrap().current_path, root);
    }

    #[test]
    fn section1353_completed_search_missing_container_returns_to_derived_root() {
        for is_zip in [false, true] {
            for aggregate in [false, true] {
                let root = PathBuf::from(if is_zip { "C:/gone.zip" } else { "C:/gone" });
                let mut state = GlobalSearchState::default();
                state.aggregate = aggregate;
                state.drill = Some(DrillState {
                    container_root: root.clone(),
                    current_path: root,
                    is_zip,
                });
                assert!(!state.reconcile_completed_drill());
                state.done = true;
                assert!(state.reconcile_completed_drill());
                assert!(state.drill.is_none());
                assert_eq!(
                    state.view(),
                    if aggregate {
                        GlobalSearchView::Aggregated
                    } else {
                        GlobalSearchView::Flat
                    }
                );
            }
        }
    }

    #[test]
    fn section1353_search_stream_late_hit_preserves_drill_and_active_facet() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        app.active_quick_folder_slot = None;
        let root = app.tmp.path().join("refresh-search");
        let current = root.join("A/sub");
        std::fs::create_dir_all(&current).unwrap();
        std::fs::create_dir_all(root.join("B")).unwrap();
        let later = current.join("later.jpg");
        let early = root.join("B/early.jpg");
        for path in [&later, &early] {
            std::fs::write(path, b"page").unwrap();
        }
        let hit = |path: &Path| GlobalHit {
            kind: fixture_hit_kind(&(path.to_string_lossy().into_owned())),
            path: path.to_string_lossy().into_owned(),
            score: 1.0,
            stars: 0,
            mtime: 0,
            file_size: Some(4),
        };
        app.global_search.drill = Some(DrillState {
            container_root: root,
            current_path: current.clone(),
            is_zip: false,
        });
        app.global_search.aggregate_auto = false;
        let ctx = egui::Context::default();
        let settle = |app: &mut crate::app::App, hits: usize| {
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                app.poll_global_search_events(&ctx);
                let prepare = app.global_search.page_edit_prepare.as_ref().unwrap();
                if app.global_search.all_hits.len() == hits
                    && prepare.in_flight.is_none()
                    && prepare.desired.is_none()
                {
                    break;
                }
                assert!(Instant::now() < deadline, "search refresh did not settle");
                std::thread::yield_now();
            }
        };
        app.begin_search_page_edit_prepare_for_test(&ctx);
        let (seed, rx) = crossbeam_channel::unbounded();
        app.global_search.pending = Some(SearchProducer::Metadata(
            crate::indexer_manager::SearchHandle {
                cancel: Arc::new(AtomicBool::new(false)),
                rx,
            },
        ));
        seed.send(SearchStreamEvent::Batch {
            hits: vec![hit(&later)],
            scanned_candidates: 1,
            valid_hits: 1,
            visibility_notice: None,
        })
        .unwrap();
        seed.send(SearchStreamEvent::Done {
            truncated: false,
            reason: DoneReason::Complete,
        })
        .unwrap();
        settle(&mut app, 1);
        app.settings.facet_filter.exts.insert("jpg".into());
        let filter = app.settings.facet_filter.clone();
        let route = app.facet_navigation.route().clone();
        app.global_search.reset_for_refresh();
        app.begin_search_page_edit_prepare_for_test(&ctx);
        let (stream, rx) = crossbeam_channel::unbounded();
        app.global_search.pending = Some(SearchProducer::Metadata(
            crate::indexer_manager::SearchHandle {
                cancel: Arc::new(AtomicBool::new(false)),
                rx,
            },
        ));
        stream
            .send(SearchStreamEvent::Batch {
                hits: vec![hit(&early)],
                scanned_candidates: 1,
                valid_hits: 1,
                visibility_notice: None,
            })
            .unwrap();
        settle(&mut app, 1);
        assert!(!app.global_search.done);
        assert_eq!(
            app.global_search.drill.as_ref().unwrap().current_path,
            current
        );
        assert_eq!(app.facet_navigation.route(), &route);
        assert_eq!(app.settings.facet_filter, filter);
        stream
            .send(SearchStreamEvent::Batch {
                hits: vec![hit(&later)],
                scanned_candidates: 2,
                valid_hits: 2,
                visibility_notice: None,
            })
            .unwrap();
        stream
            .send(SearchStreamEvent::Done {
                truncated: false,
                reason: DoneReason::Complete,
            })
            .unwrap();
        settle(&mut app, 2);
        assert_eq!(
            app.global_search.drill.as_ref().unwrap().current_path,
            current
        );
        assert_eq!(app.facet_navigation.route(), &route);
        assert_eq!(app.settings.facet_filter, filter);
        assert_eq!(app.items.len(), 1);
        assert_eq!(app.items[0].name(), "later.jpg");
    }

    #[test]
    fn aggregate_toggle_and_drill_derive_view() {
        let mut state = GlobalSearchState::default();
        // drill なし + aggregate=false → 一覧
        assert_eq!(state.view(), GlobalSearchView::Flat);
        // drill なし + aggregate=true → 集約
        state.aggregate = true;
        assert_eq!(state.view(), GlobalSearchView::Aggregated);
        // drill が立っていれば aggregate の値に関わらずドリルイン優先
        state.drill = Some(DrillState {
            container_root: PathBuf::from("c:/a"),
            current_path: PathBuf::from("c:/a"),
            is_zip: false,
        });
        assert!(matches!(state.view(), GlobalSearchView::DrilledInto { .. }));
        // drill を外すと aggregate に応じた戻り先 (ここでは集約) になる
        state.drill = None;
        assert_eq!(state.view(), GlobalSearchView::Aggregated);
    }

    #[test]
    fn auto_switch_to_aggregate_above_threshold() {
        let mut state = GlobalSearchState::default();
        // 既定: 一覧 + 自動制御下
        assert!(!state.aggregate);
        assert!(state.aggregate_auto);
        // 閾値ちょうどでは切り替わらない
        state.total_valid = AGGREGATE_AUTO_THRESHOLD;
        state.maybe_auto_switch_aggregate();
        assert!(!state.aggregate);
        // 閾値超で集約へ自動切替
        state.total_valid = AGGREGATE_AUTO_THRESHOLD + 1;
        state.maybe_auto_switch_aggregate();
        assert!(state.aggregate);
        // ユーザーが固定したら (aggregate_auto=false) 以降は自動で動かない
        state.aggregate_auto = false;
        state.aggregate = false;
        state.total_valid = AGGREGATE_AUTO_THRESHOLD * 100;
        state.maybe_auto_switch_aggregate();
        assert!(!state.aggregate, "aggregate_auto=false なら自動切替しない");
    }

    #[test]
    fn reset_clears_all_transient_state() {
        // Codex round-9 Should-fix #2 回帰: reset_for_new_query で all_hits / view /
        // done / truncated / total_* が全部クリアされる (close 時に相当の処理を走らせる想定)
        let mut state = GlobalSearchState::default();
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("c:/a/1.jpg")),
            path: "c:/a/1.jpg".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 0,
        });
        state.drill = Some(DrillState {
            container_root: PathBuf::from("c:/a"),
            current_path: PathBuf::from("c:/a"),
            is_zip: false,
        });
        state.done = true;
        state.truncated = true;
        state.total_valid = 42;
        state.total_scanned = 100;
        state.reject_message = Some("test".into());

        state.reset_for_new_query();

        assert!(state.all_hits.is_empty());
        assert!(state.containers.is_empty());
        assert_eq!(state.view(), GlobalSearchView::Flat);
        assert!(!state.done);
        assert!(!state.truncated);
        assert_eq!(state.total_valid, 0);
        assert_eq!(state.total_scanned, 0);
        assert!(state.reject_message.is_none());
    }

    #[test]
    fn is_searching_uses_reservation_and_run_without_reading_the_draft() {
        use crate::search_input_quiet::SearchInputQuietReservation;
        let mut state = GlobalSearchState::default();
        state.active = true;
        assert!(!state.is_searching());

        state.metadata_draft = "draft".into();
        assert!(!state.is_searching(), "an unsubmitted draft is idle");
        state.input_quiet = Some(SearchInputQuietReservation::arm(Duration::ZERO));
        assert!(state.is_searching());
        state.input_quiet = None;
        assert!(
            !state.is_searching(),
            "discarding the reservation ends the wait"
        );

        state.metadata_run.query = "accepted".into();
        state.metadata_draft.clear();
        assert!(
            state.is_searching(),
            "clearing a draft cannot hide a running request"
        );
        state.done = true;
        assert!(!state.is_searching());
    }

    #[test]
    fn all_hits_preserved_for_drill_down() {
        let mut state = GlobalSearchState::default();
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("c:/a/1.jpg")),
            path: "c:/a/1.jpg".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 0,
        });
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("c:/a/2.jpg")),
            path: "c:/a/2.jpg".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 0,
        });
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("c:/b/x.jpg")),
            path: "c:/b/x.jpg".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 0,
        });
        // containers は 2 つに集約されているが、all_hits は 3 つ保持
        assert_eq!(state.containers.len(), 2);
        assert_eq!(state.all_hits.len(), 3);
    }

    #[test]
    fn accumulate_mixed_folders_and_zips() {
        let mut state = GlobalSearchState::default();
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&(zip_hit("c:/album.zip", "0001.jpg"))),
            path: zip_hit("c:/album.zip", "0001.jpg"),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 0,
        });
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&(zip_hit("c:/album.zip", "0002.jpg"))),
            path: zip_hit("c:/album.zip", "0002.jpg"),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 0,
        });
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("c:/photos/x.jpg")),
            path: "c:/photos/x.jpg".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 0,
        });
        let zip = state
            .containers
            .get(&PathBuf::from("c:/album.zip"))
            .unwrap();
        assert_eq!(zip.hit_count, 2);
        assert_eq!(zip.kind, SearchContainerKind::Zip);
        let folder = state.containers.get(&PathBuf::from("c:/photos")).unwrap();
        assert_eq!(folder.hit_count, 1);
        assert_eq!(folder.kind, SearchContainerKind::Folder);
    }

    // ヒット: C:/root/a.jpg, C:/root/sub/b.jpg, C:/root/sub/deeper/c.jpg
    // ドリルルート: C:/root → DFS 順列は [root, sub, sub/deeper]。
    #[test]
    fn collect_hit_folders_dfs_is_preorder() {
        let hits = vec![
            GlobalHit {
                kind: fixture_hit_kind(&("C:/root/a.jpg")),
                path: "C:/root/a.jpg".into(),
                score: 1.0,
                mtime: 0,
                file_size: None,
                stars: 0,
            },
            GlobalHit {
                kind: fixture_hit_kind(&("C:/root/sub/b.jpg")),
                path: "C:/root/sub/b.jpg".into(),
                score: 1.0,
                mtime: 0,
                file_size: None,
                stars: 0,
            },
            GlobalHit {
                kind: fixture_hit_kind(&("C:/root/sub/deeper/c.jpg")),
                path: "C:/root/sub/deeper/c.jpg".into(),
                score: 1.0,
                mtime: 0,
                file_size: None,
                stars: 0,
            },
        ];
        let got = collect_hit_folders_dfs(&hits, &PathBuf::from("C:/root"));
        assert_eq!(
            got,
            vec![
                PathBuf::from("C:/root"),
                PathBuf::from("C:/root/sub"),
                PathBuf::from("C:/root/sub/deeper"),
            ]
        );
    }

    // 同階層 2 兄弟のうち片方にしかヒットがない場合、枝刈りされる。
    #[test]
    fn collect_hit_folders_dfs_prunes_empty_branches() {
        let hits = vec![GlobalHit {
            kind: fixture_hit_kind(&("C:/root/yes/found.jpg")),
            path: "C:/root/yes/found.jpg".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 0,
        }];
        let got = collect_hit_folders_dfs(&hits, &PathBuf::from("C:/root"));
        // "no" サブフォルダはヒットを持たないので列挙されない
        assert_eq!(
            got,
            vec![PathBuf::from("C:/root"), PathBuf::from("C:/root/yes")]
        );
    }

    // build_drilled_items: current_path に直接ヒット + ヒット持ちサブを Folder として
    // 並べる。current_path と異なる兄弟 (別 container) のヒットは無視される。
    #[test]
    fn build_drilled_items_mixes_subfolders_and_direct_files() {
        let mut state = GlobalSearchState::default();
        for p in [
            "C:/root/a.jpg",
            "C:/root/b.jpg",
            "C:/root/sub/c.jpg",
            "C:/other/z.jpg", // 別ツリー, current_path 配下ではない
        ] {
            state.accumulate_hit(&GlobalHit {
                kind: fixture_hit_kind(&(p)),
                path: p.into(),
                score: 1.0,
                mtime: 0,
                file_size: None,
                stars: 0,
            });
        }
        let (items, metas) = build_drilled_items(
            &state,
            Path::new("C:/root"),
            false,
            crate::settings::SortOrder::FileName,
            &[true; 6],
            0,
        );
        assert_eq!(items.len(), metas.len());
        // 期待: Folder("C:/root/sub") + Image("C:/root/a.jpg") + Image("C:/root/b.jpg")
        let paths: Vec<_> = items
            .iter()
            .map(|it| match it {
                GridItem::Folder(p) => ("Folder", p.clone()),
                GridItem::Image(p) => ("Image", p.clone()),
                _ => ("Other", PathBuf::new()),
            })
            .collect();
        assert_eq!(paths[0], ("Folder", PathBuf::from("C:/root/sub")));
        assert_eq!(paths[1], ("Image", PathBuf::from("C:/root/a.jpg")));
        assert_eq!(paths[2], ("Image", PathBuf::from("C:/root/b.jpg")));
    }

    // -------------------------------------------------------------------
    // ユーザー要望テスト (2026-04): Ctrl+G 検索結果の表示 / 階層ドリル / Ctrl+↑↓
    // -------------------------------------------------------------------

    /// Ctrl+G drill-in 直下に PDF / ZIP / 画像 のヒットが混在したとき、
    /// `build_drilled_items` が拡張子で正しく `GridItem::{PdfFile, ZipFile, Image}`
    /// に分類すること。
    ///
    /// 2026-04 ユーザー報告: ScanSnap (PDF だらけのフォルダ) で drill-in すると
    /// 全サムネ「画像フォーマット判定不可」で失敗していた。その回帰ガード。
    #[test]
    fn build_drilled_items_classifies_pdf_zip_and_image_by_extension() {
        let representative =
            image_representative_from_hit("C:/mix/a.epub", IndexKind::Pdf).unwrap();
        assert_eq!(representative.pdf_page, Some(0));
        assert_eq!(representative.path, PathBuf::from("C:/mix/a.epub"));
        let mut state = GlobalSearchState::default();
        for p in [
            "C:/mix/a.pdf",
            "C:/mix/a2.epub",
            "C:/mix/b.zip",
            "C:/mix/c.png",
            "C:/mix/d.jpg",
        ] {
            state.accumulate_hit(&GlobalHit {
                kind: fixture_hit_kind(&(p)),
                path: p.into(),
                score: 1.0,
                mtime: 0,
                file_size: None,
                stars: 0,
            });
        }
        let (items, _) = build_drilled_items(
            &state,
            Path::new("C:/mix"),
            false,
            crate::settings::SortOrder::FileName,
            &[true; 6],
            0,
        );
        // 期待: 名前昇順で a.pdf → b.zip → c.png → d.jpg
        let kinds: Vec<&'static str> = items
            .iter()
            .map(|it| match it {
                GridItem::PdfFile(_) => "PdfFile",
                GridItem::ZipFile(_) => "ZipFile",
                GridItem::Image(_) => "Image",
                GridItem::Folder(_) => "Folder",
                _ => "Other",
            })
            .collect();
        assert_eq!(
            kinds,
            vec!["PdfFile", "PdfFile", "ZipFile", "Image", "Image"]
        );
    }

    /// Flat keeps archive-book hits and skips legacy ZIP member hits.
    #[test]
    fn build_flat_items_sorts_classifies_and_skips_zip() {
        let mut state = GlobalSearchState::default();
        for p in [
            "c:/a/2.jpg",
            "c:/b/1.png",
            "c:/c/doc.pdf",
            "c:/d/clip.mp4",
            "c:/g/book.epub",
        ] {
            state.accumulate_hit(&GlobalHit {
                kind: fixture_hit_kind(&(p)),
                path: p.into(),
                score: 1.0,
                mtime: 0,
                file_size: None,
                stars: 0,
            });
        }
        // ZIP member hits remain excluded; archive books are visible.
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&(zip_hit("c:/e/album.zip", "x.jpg"))),
            path: zip_hit("c:/e/album.zip", "x.jpg"),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 0,
        });
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("c:/f/plain.zip")),
            path: "c:/f/plain.zip".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 0,
        });
        let (items, metas) =
            build_flat_items(&state, crate::settings::SortOrder::FileName, &[true; 6], 0);
        assert_eq!(items.len(), 6, "ZIP 内エントリだけを除外する");
        assert_eq!(items.len(), metas.len());
        // ファイル名順: 1.png → 2.jpg → clip.mp4 → doc.pdf
        let kinds: Vec<&str> = items
            .iter()
            .map(|it| match it {
                GridItem::Image(_) => "Image",
                GridItem::PdfFile(_) => "PdfFile",
                GridItem::Video(_) => "Video",
                GridItem::ZipFile(_) => "ZipFile",
                _ => "Other",
            })
            .collect();
        assert_eq!(
            kinds,
            vec!["Image", "Image", "PdfFile", "Video", "PdfFile", "ZipFile"]
        );
    }

    #[test]
    fn flat_and_drilled_search_apply_name_and_numeric_desc() {
        let mut state = GlobalSearchState::default();
        for path in ["c:/results/page2.jpg", "c:/results/page10.jpg"] {
            state.accumulate_hit(&GlobalHit {
                kind: fixture_hit_kind(&(path)),
                path: path.into(),
                score: 1.0,
                mtime: 0,
                file_size: Some(1),
                stars: 0,
            });
        }
        let names = |items: &[GridItem]| {
            items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>()
        };

        for order in [
            crate::settings::SortOrder::FileNameDesc,
            crate::settings::SortOrder::NumericDesc,
        ] {
            let (flat, _) = build_flat_items(&state, order, &[true; 6], 0);
            let (drilled, _) =
                build_drilled_items(&state, Path::new("c:/results"), false, order, &[true; 6], 0);
            assert_eq!(names(&flat), ["page10.jpg", "page2.jpg"], "{order:?}");
            assert_eq!(names(&drilled), names(&flat), "{order:?}");
        }
    }

    /// build_flat_items: rating_filter で個々のヒットを絞れる (一覧ビューでは★有効、§6)。
    #[test]
    fn build_flat_items_applies_rating_filter() {
        let mut state = GlobalSearchState::default();
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("c:/a/keep.jpg")),
            path: "c:/a/keep.jpg".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 3,
        });
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("c:/a/drop.jpg")),
            path: "c:/a/drop.jpg".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 1,
        });
        let mut rf = [false; 6];
        rf[3] = true;
        let (items, _) = build_flat_items(&state, crate::settings::SortOrder::FileName, &rf, 0);
        assert_eq!(items.len(), 1);
        assert!(matches!(&items[0], GridItem::Image(p) if p.ends_with("keep.jpg")));
    }

    /// build_flat_items: SortOrder::DateDesc / DateAsc が GlobalHit.mtime を使って
    /// ソートする (§4.3.3、§5.2)。
    #[test]
    fn build_flat_items_sorts_by_mtime_for_date_order() {
        let mut state = GlobalSearchState::default();
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("c:/a/mid.jpg")),
            path: "c:/a/mid.jpg".into(),
            score: 1.0,
            mtime: 200,
            file_size: None,
            stars: 0,
        });
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("c:/a/new.jpg")),
            path: "c:/a/new.jpg".into(),
            score: 1.0,
            mtime: 300,
            file_size: None,
            stars: 0,
        });
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("c:/a/old.jpg")),
            path: "c:/a/old.jpg".into(),
            score: 1.0,
            mtime: 100,
            file_size: None,
            stars: 0,
        });
        let names = |items: &[GridItem]| -> Vec<String> {
            items
                .iter()
                .map(|it| match it {
                    GridItem::Image(p) => p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("")
                        .to_string(),
                    _ => String::new(),
                })
                .collect()
        };
        let (desc, _) =
            build_flat_items(&state, crate::settings::SortOrder::DateDesc, &[true; 6], 0);
        assert_eq!(names(&desc), vec!["new.jpg", "mid.jpg", "old.jpg"]);
        let (asc, _) = build_flat_items(&state, crate::settings::SortOrder::DateAsc, &[true; 6], 0);
        assert_eq!(names(&asc), vec!["old.jpg", "mid.jpg", "new.jpg"]);
    }

    #[test]
    fn global_fs_hits_sort_real_zero_before_known_and_unknown_last_in_both_directions() {
        let mut state = GlobalSearchState::default();
        for (name, file_size) in [
            ("unknown.jpg", None),
            ("ten.jpg", Some(10)),
            ("zero.jpg", Some(0)),
        ] {
            state.accumulate_hit(&GlobalHit {
                kind: fixture_hit_kind(&(format!("c:/sizes/{name}"))),
                path: format!("c:/sizes/{name}"),
                score: 1.0,
                mtime: 1,
                file_size,
                stars: 0,
            });
        }
        let names = |items: &[GridItem]| {
            items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>()
        };

        let (flat_asc, _) =
            build_flat_items(&state, crate::settings::SortOrder::SizeAsc, &[true; 6], 0);
        let (flat_desc, _) =
            build_flat_items(&state, crate::settings::SortOrder::SizeDesc, &[true; 6], 0);
        assert_eq!(names(&flat_asc), ["zero.jpg", "ten.jpg", "unknown.jpg"]);
        assert_eq!(names(&flat_desc), ["ten.jpg", "zero.jpg", "unknown.jpg"]);

        let (drill_asc, _) = build_drilled_items(
            &state,
            Path::new("c:/sizes"),
            false,
            crate::settings::SortOrder::SizeAsc,
            &[true; 6],
            0,
        );
        let (drill_desc, _) = build_drilled_items(
            &state,
            Path::new("c:/sizes"),
            false,
            crate::settings::SortOrder::SizeDesc,
            &[true; 6],
            0,
        );
        assert_eq!(names(&drill_asc), names(&flat_asc));
        assert_eq!(names(&drill_desc), names(&flat_desc));

        // Sizeでは合成Folderが全てUnknownなので、同値tieも一覧と同じWindows名比較にする。
        // PathBufのordinal順なら大文字Zが先になる入力で差を直接固定する。
        let mut folder_state = GlobalSearchState::default();
        for path in ["c:/sizes/Zebra/z.jpg", "c:/sizes/alpha/a.jpg"] {
            folder_state.accumulate_hit(&GlobalHit {
                kind: fixture_hit_kind(&(path)),
                path: path.into(),
                score: 1.0,
                mtime: 1,
                file_size: Some(1),
                stars: 0,
            });
        }
        let (folders, _) = build_drilled_items(
            &folder_state,
            Path::new("c:/sizes"),
            false,
            crate::settings::SortOrder::SizeAsc,
            &[true; 6],
            0,
        );
        assert_eq!(names(&folders), ["alpha", "Zebra"]);
    }

    #[test]
    fn audio_hit_materializes_as_audio_in_flat_and_drilled_views() {
        let mut state = GlobalSearchState::default();
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("c:/music/MixedCase.FLAC")),
            path: "c:/music/MixedCase.FLAC".into(),
            score: 1.0,
            mtime: 100,
            file_size: None,
            stars: 0,
        });

        let (flat, _) =
            build_flat_items(&state, crate::settings::SortOrder::FileName, &[true; 6], 0);
        assert!(matches!(&flat[..], [GridItem::Audio(p)] if p.ends_with("MixedCase.FLAC")));

        let (drilled, _) = build_drilled_items(
            &state,
            Path::new("c:/music"),
            false,
            crate::settings::SortOrder::FileName,
            &[true; 6],
            0,
        );
        assert!(matches!(&drilled[..], [GridItem::Audio(p)] if p.ends_with("MixedCase.FLAC")));
        assert!(is_fullscreen_target(drilled.first()));
    }

    /// 多階層のフォルダ構造の一部だけがヒットしたとき、drill-in でヒットを含む
    /// **直接の子フォルダ** のみ (ヒットなしの兄弟 / 枝は枝刈り) が表示されること。
    ///
    /// 構造:
    /// ```
    /// /root/
    ///   year2024/
    ///     jan/  matches/  X.png     ← hit
    ///     feb/            Y.png     ← no hit (pruned)
    ///   year2023/
    ///     jan/            Z.png     ← no hit (pruned)
    /// ```
    /// ヒットは `/root/year2024/jan/matches/X.png` の 1 件のみ。
    /// - `/root` でドリル → `year2024` (1 件持ち) だけが並ぶ (year2023 は枝刈り)
    /// - `/root/year2024` でドリル → `jan` だけが並ぶ (feb は枝刈り)
    /// - `/root/year2024/jan` でドリル → `matches` フォルダだけが並ぶ
    #[test]
    fn build_drilled_items_prunes_branches_with_no_hits() {
        let mut state = GlobalSearchState::default();
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("C:/root/year2024/jan/matches/X.png")),
            path: "C:/root/year2024/jan/matches/X.png".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 0,
        });
        // 上記以外にもヒットを入れておく (別枝が干渉しないことを確認)
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("C:/root/year2024/jan/matches/Y.png")),
            path: "C:/root/year2024/jan/matches/Y.png".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 0,
        });

        // Level 1: /root でドリル → year2024 のみ
        let (l1, _) = build_drilled_items(
            &state,
            Path::new("C:/root"),
            false,
            crate::settings::SortOrder::FileName,
            &[true; 6],
            0,
        );
        assert_eq!(l1.len(), 1, "level1 item count");
        assert!(matches!(&l1[0], GridItem::Folder(p) if p == &PathBuf::from("C:/root/year2024")));

        // Level 2: /root/year2024 → jan のみ (feb は枝刈り)
        let (l2, _) = build_drilled_items(
            &state,
            Path::new("C:/root/year2024"),
            false,
            crate::settings::SortOrder::FileName,
            &[true; 6],
            0,
        );
        assert_eq!(l2.len(), 1, "level2 item count");
        assert!(
            matches!(&l2[0], GridItem::Folder(p) if p == &PathBuf::from("C:/root/year2024/jan"))
        );

        // Level 3: /root/year2024/jan → matches のみ
        let (l3, _) = build_drilled_items(
            &state,
            Path::new("C:/root/year2024/jan"),
            false,
            crate::settings::SortOrder::FileName,
            &[true; 6],
            0,
        );
        assert_eq!(l3.len(), 1, "level3 item count");
        assert!(matches!(&l3[0],
                GridItem::Folder(p) if p == &PathBuf::from("C:/root/year2024/jan/matches")));

        // Level 4: /root/year2024/jan/matches → 画像 2 件が直下に並ぶ
        let (l4, _) = build_drilled_items(
            &state,
            Path::new("C:/root/year2024/jan/matches"),
            false,
            crate::settings::SortOrder::FileName,
            &[true; 6],
            0,
        );
        assert_eq!(l4.len(), 2, "level4 item count");
        for it in &l4 {
            assert!(matches!(it, GridItem::Image(_)));
        }
    }

    /// ZIP コンテナへ drill-in したときは、その ZIP のエントリだけがフラットに
    /// 並ぶこと (他の ZIP や通常フォルダのヒットは含まれない)。
    ///
    /// Result paths retain display spelling; container matching uses normalized keys.
    #[test]
    fn build_drilled_zip_items_shows_only_entries_of_target_zip() {
        let mut state = GlobalSearchState::default();
        for p in [
            zip_hit("C:/Archives/Target.ZIP", "folder/pic1.jpg"),
            zip_hit("c:/archives/target.zip", "folder/pic2.jpg"),
            zip_hit("c:/archives/other.zip", "x.jpg"), // 別 ZIP
            "c:/loose/z.jpg".to_string(),              // 通常ファイル
        ] {
            state.accumulate_hit(&GlobalHit {
                kind: fixture_hit_kind(&(p)),
                path: p,
                score: 1.0,
                mtime: 0,
                file_size: None,
                stars: 0,
            });
        }
        let (items, _) = build_drilled_items(
            &state,
            Path::new("C:/archives/target.zip"),
            /*is_zip=*/ true,
            crate::settings::SortOrder::FileName,
            &[true; 6],
            0,
        );
        assert_eq!(items.len(), 2, "target.zip のエントリ数");
        for it in &items {
            assert!(matches!(it, GridItem::ZipImage { .. }));
            if let GridItem::ZipImage { zip_path, .. } = it {
                assert_eq!(zip_path, &PathBuf::from("C:/archives/target.zip"));
            }
        }
    }

    // -------------------------------------------------------------------
    // rating_filter (★) を build_drilled_items に渡したときの絞り込み挙動。
    // 2026-04 仕様: drilled view では★フィルタが「直下ファイル」と
    // 「サブフォルダのバッジ件数」両方に効く (件数 0 のサブフォルダは枝刈り)。
    // -------------------------------------------------------------------

    /// rating_filter で直下ファイル + サブフォルダ件数の両方が絞り込まれる。
    /// ★3 のみを有効にしたフィルタを渡すと:
    /// - 直下ファイル: ★3 のみ残る
    /// - サブフォルダバッジ: ★3 ヒット数のみカウント、0 件サブフォルダは枝刈り
    #[test]
    fn build_drilled_items_filters_direct_files_and_subfolder_counts_by_rating() {
        let mut state = GlobalSearchState::default();
        // 直下: ★3 1 枚 + ★1 1 枚 + ★なし 1 枚
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("C:/root/keep.jpg")),
            path: "C:/root/keep.jpg".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 3,
        });
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("C:/root/drop_low.jpg")),
            path: "C:/root/drop_low.jpg".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 1,
        });
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("C:/root/drop_unrated.jpg")),
            path: "C:/root/drop_unrated.jpg".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 0,
        });
        // sub_keep: ★3 が 1 件含まれる → バッジ 1
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("C:/root/sub_keep/a.jpg")),
            path: "C:/root/sub_keep/a.jpg".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 3,
        });
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("C:/root/sub_keep/b.jpg")),
            path: "C:/root/sub_keep/b.jpg".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 1,
        });
        // sub_drop: ★3 ヒットなし → 枝刈り
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&("C:/root/sub_drop/a.jpg")),
            path: "C:/root/sub_drop/a.jpg".into(),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 0,
        });

        // ★3 のみ ON
        let mut rf = [false; 6];
        rf[3] = true;

        let (items, _) = build_drilled_items(
            &state,
            Path::new("C:/root"),
            false,
            crate::settings::SortOrder::FileName,
            &rf,
            0,
        );
        // 期待: Folder("sub_keep") + Image("keep.jpg") のみ
        assert_eq!(items.len(), 2, "items 数");
        assert!(
            matches!(&items[0], GridItem::Folder(p) if p == &PathBuf::from("C:/root/sub_keep"))
        );
        assert!(matches!(&items[1], GridItem::Image(p) if p == &PathBuf::from("C:/root/keep.jpg")));
    }

    /// rating_filter が全 ON ([true; 6]) のときは何も絞らない (= 旧挙動と同じ)。
    #[test]
    fn build_drilled_items_no_rating_filter_is_passthrough() {
        let mut state = GlobalSearchState::default();
        for p in ["C:/root/a.jpg", "C:/root/b.jpg", "C:/root/sub/c.jpg"] {
            state.accumulate_hit(&GlobalHit {
                kind: fixture_hit_kind(&(p)),
                path: p.into(),
                score: 1.0,
                mtime: 0,
                file_size: None,
                stars: 0,
            });
        }
        let (items_all_on, _) = build_drilled_items(
            &state,
            Path::new("C:/root"),
            false,
            crate::settings::SortOrder::FileName,
            &[true; 6],
            0,
        );
        // sub フォルダ + 直下 2 件 = 3
        assert_eq!(items_all_on.len(), 3);
    }

    /// ZIP drilled view も同様に rating_filter で entries を絞れる。
    #[test]
    fn build_drilled_zip_items_filters_by_rating() {
        let sep = crate::search_norm::ZIP_ENTRY_SEP;
        let mut state = GlobalSearchState::default();
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&(format!("c:/archives/target.zip{sep}keep.jpg"))),
            path: format!("c:/archives/target.zip{sep}keep.jpg"),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 3,
        });
        state.accumulate_hit(&GlobalHit {
            kind: fixture_hit_kind(&(format!("c:/archives/target.zip{sep}drop.jpg"))),
            path: format!("c:/archives/target.zip{sep}drop.jpg"),
            score: 1.0,
            mtime: 0,
            file_size: None,
            stars: 1,
        });
        let mut rf = [false; 6];
        rf[3] = true;
        let (items, _) = build_drilled_items(
            &state,
            Path::new("C:/archives/target.zip"),
            /*is_zip=*/ true,
            crate::settings::SortOrder::FileName,
            &rf,
            0,
        );
        assert_eq!(items.len(), 1);
        if let GridItem::ZipImage { entry_name, .. } = &items[0] {
            assert_eq!(entry_name, "keep.jpg");
        } else {
            panic!("expected ZipImage");
        }
    }

    /// `hit_rating_key` がレーティング DB キー形式 (App::page_path_key 互換) に変換する。
    #[test]
    fn hit_rating_key_handles_zip_and_regular_paths() {
        // 通常ファイル
        let k = hit_rating_key("C:/photos/a.jpg");
        assert_eq!(
            k,
            crate::adjustment_db::normalize_path(Path::new("C:/photos/a.jpg"))
        );
        // ZIP エントリ (\x1F セパレータ)
        let zip_key = format!("c:/album.zip{}IMG.JPG", crate::search_norm::ZIP_ENTRY_SEP);
        let k2 = hit_rating_key(&zip_key);
        let expected = format!(
            "{}::{}",
            crate::adjustment_db::normalize_path(Path::new("c:/album.zip")),
            "img.jpg"
        );
        assert_eq!(k2, expected);
    }

    /// Ctrl+G ストリーミング rebuild でサムネを使い回せるよう、
    /// `thumb_reuse_key` が path / variant ごとに決定的なキーを返すこと。
    /// 同じ Image パスは同じキー、異なる variant は別キーになる。
    #[test]
    fn thumb_reuse_key_distinguishes_variants_and_paths() {
        let img1 = GridItem::Image(PathBuf::from("c:/a.jpg"));
        let img1_dup = GridItem::Image(PathBuf::from("c:/a.jpg"));
        let img2 = GridItem::Image(PathBuf::from("c:/b.jpg"));
        let folder1 = GridItem::Folder(PathBuf::from("c:/a.jpg")); // 同じパスでも variant 別
        assert_eq!(thumb_reuse_key(&img1), thumb_reuse_key(&img1_dup));
        assert_ne!(thumb_reuse_key(&img1), thumb_reuse_key(&img2));
        assert_ne!(thumb_reuse_key(&img1), thumb_reuse_key(&folder1));
    }

    /// `SearchContainer` は representative が変わったら別キー扱い (代表サムネが
    /// 切り替わったら使い回さず、新しい代表のサムネを生成し直す)。
    #[test]
    fn thumb_reuse_key_search_container_invalidates_on_representative_change() {
        let path = PathBuf::from("c:/folder");
        let rep1 = ContainerRepresentative {
            path: PathBuf::from("c:/folder/a.jpg"),
            zip_entry: None,
            pdf_page: None,
        };
        let rep2 = ContainerRepresentative {
            path: PathBuf::from("c:/folder/b.jpg"),
            zip_entry: None,
            pdf_page: None,
        };
        let make = |rep: Option<ContainerRepresentative>| GridItem::SearchContainer {
            path: path.clone(),
            kind: SearchContainerKind::Folder,
            hit_count: 0,
            representative: rep,
        };
        assert_eq!(
            thumb_reuse_key(&make(Some(rep1.clone()))),
            thumb_reuse_key(&make(Some(rep1.clone())))
        );
        assert_ne!(
            thumb_reuse_key(&make(Some(rep1))),
            thumb_reuse_key(&make(Some(rep2.clone())))
        );
        assert_ne!(
            thumb_reuse_key(&make(Some(rep2))),
            thumb_reuse_key(&make(None))
        );
    }

    // -----------------------------------------------------------------------
    // compute_search_video_candidates — respawn_search_video_thread 内の
    // 候補選択ロジック (Codex review 反映)。
    // -----------------------------------------------------------------------

    fn make_video(p: &str) -> GridItem {
        GridItem::Video(PathBuf::from(p))
    }

    /// `ThumbnailState::Loaded` を実際の `egui::TextureHandle` 付きで構築する。
    /// egui::Context::default() + load_texture でテスト用ダミーテクスチャを作れる
    /// パターン (src/app/tests.rs:poll_fs_nav_lock_waits_for_items_generation_bump
    /// と同じ手法)。
    fn make_loaded_state() -> ThumbnailState {
        let ctx = eframe::egui::Context::default();
        let tex = ctx.load_texture(
            "test_loaded",
            eframe::egui::ColorImage::filled([1, 1], eframe::egui::Color32::WHITE),
            eframe::egui::TextureOptions::LINEAR,
        );
        ThumbnailState::loaded_raster(
            tex,
            crate::thumb_loader::ThumbLoadOrigin::SourceIntrinsic,
            false,
            64,
            crate::source_coverage::SourceCoverage::FullSource,
            None,
            None,
        )
    }

    #[test]
    fn candidates_skips_already_loaded_videos() {
        // Codex notes #1 反映: 実際の `Loaded` 状態 (TextureHandle 付き) を使い、
        // 「Loaded の動画は候補から除外」を直接検証する。
        let items = vec![make_video("c:/loaded.mp4"), make_video("c:/pending.mp4")];
        let thumbs = vec![make_loaded_state(), ThumbnailState::Pending];
        let pins = HashSet::new();
        let result = App::compute_search_video_candidates(&items, &thumbs, &pins, false);
        assert_eq!(result.len(), 1, "Loaded 動画は除外、Pending のみ候補");
        assert_eq!(result[0].1, PathBuf::from("c:/pending.mp4"));
        assert_eq!(result[0].0, 1, "Pending 動画の元 idx (=1) が保持される");
    }

    #[test]
    fn candidates_includes_pending_evicted_failed_states() {
        // `Loaded` 以外の状態は全て候補に入る (Pending / Evicted / Failed / Requested)。
        // これは「Loaded のみ除外」ルールの対偶確認。
        let items = vec![
            make_video("c:/a.mp4"),
            make_video("c:/b.mp4"),
            make_video("c:/c.mp4"),
        ];
        let thumbs = vec![
            ThumbnailState::Pending,
            ThumbnailState::Evicted,
            ThumbnailState::Failed,
        ];
        let pins = HashSet::new();
        let result = App::compute_search_video_candidates(&items, &thumbs, &pins, false);
        assert_eq!(result.len(), 3, "Pending/Evicted/Failed は全て候補に入る");
    }

    #[test]
    fn candidates_non_video_items_are_ignored() {
        let items = vec![
            GridItem::Image(PathBuf::from("c:/img.jpg")),
            GridItem::Folder(PathBuf::from("c:/folder")),
            make_video("c:/v.mp4"),
        ];
        let thumbs = vec![ThumbnailState::Pending; 3];
        let pins = HashSet::new();
        let result = App::compute_search_video_candidates(&items, &thumbs, &pins, false);
        assert_eq!(result.len(), 1, "非動画 (Image/Folder) は候補に入らない");
        assert_eq!(result[0].0, 2, "Video の元 idx (=2) が保持される");
    }

    #[test]
    fn candidates_streaming_keeps_only_pin_having_videos() {
        // streaming=true のとき、pin DB に登録のない動画は除外される。
        let items = vec![make_video("c:/no_pin.mp4"), make_video("c:/has_pin.mp4")];
        let thumbs = vec![ThumbnailState::Pending, ThumbnailState::Pending];
        let mut pins = HashSet::new();
        pins.insert(PathBuf::from("c:/has_pin.mp4"));
        let result = App::compute_search_video_candidates(&items, &thumbs, &pins, true);
        assert_eq!(result.len(), 1, "streaming 中は pin 持ち動画のみ候補");
        assert_eq!(result[0].1, PathBuf::from("c:/has_pin.mp4"));
        assert_eq!(result[0].0, 1, "pin 持ち動画の元 idx (=1) が保持される");
    }

    #[test]
    fn candidates_done_includes_all_not_loaded_videos() {
        // streaming=false (= global_search.done == true) のとき、pin 有無に関わらず
        // 未 Loaded 動画は全て候補に入る (Shell API 経路で抽出)。
        let items = vec![make_video("c:/no_pin.mp4"), make_video("c:/has_pin.mp4")];
        let thumbs = vec![ThumbnailState::Pending, ThumbnailState::Pending];
        let mut pins = HashSet::new();
        pins.insert(PathBuf::from("c:/has_pin.mp4"));
        let result = App::compute_search_video_candidates(&items, &thumbs, &pins, false);
        assert_eq!(result.len(), 2, "done 状態は pin の有無に関わらず全て候補");
    }

    #[test]
    fn candidates_empty_input_returns_empty() {
        let result = App::compute_search_video_candidates(&[], &[], &HashSet::new(), false);
        assert!(result.is_empty());
    }

    #[test]
    fn candidates_streaming_no_pins_returns_empty() {
        // streaming=true で動画はあるが pin が 1 件もない → spawn 不要。
        let items = vec![make_video("c:/a.mp4"), make_video("c:/b.mp4")];
        let thumbs = vec![ThumbnailState::Pending, ThumbnailState::Pending];
        let pins = HashSet::new();
        let result = App::compute_search_video_candidates(&items, &thumbs, &pins, true);
        assert!(
            result.is_empty(),
            "streaming で pin 持ちゼロのとき候補は空 (spawn しない経路)"
        );
    }

    #[test]
    fn candidates_preserves_original_index_after_filtering() {
        // 候補に入る idx は元の items 内 idx と一致する (filter_map の enumerate)。
        let items = vec![
            GridItem::Image(PathBuf::from("c:/x.jpg")), // idx 0
            make_video("c:/a.mp4"),                     // idx 1
            GridItem::Folder(PathBuf::from("c:/d")),    // idx 2
            make_video("c:/b.mp4"),                     // idx 3
        ];
        let thumbs = vec![ThumbnailState::Pending; 4];
        let pins = HashSet::new();
        let result = App::compute_search_video_candidates(&items, &thumbs, &pins, false);
        let indices: Vec<usize> = result.iter().map(|(i, _, _)| *i).collect();
        assert_eq!(indices, vec![1, 3], "Video の元 idx (1, 3) が保持される");
    }
}

#[cfg(test)]
mod transcript_target_ui_tests {
    use super::*;
    use egui_kittest::kittest::Queryable;
    #[test]
    fn transcript_search_target_combo_handler_and_dark_light_snapshots() {
        let mut snapshots = egui_kittest::SnapshotResults::default();
        for dark in [true, false] {
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(320.0, 420.0))
                .build_ui_state(
                    move |ui, choice| {
                        crate::os_theme::apply_resolved(
                            ui.ctx(),
                            if dark {
                                crate::os_theme::ResolvedTheme::Dark
                            } else {
                                crate::os_theme::ResolvedTheme::Light
                            },
                        );
                        draw_target_combo(ui, choice, 360.0);
                    },
                    TargetChoice::All,
                );
            harness.run_steps(4);
            harness.get_by_label("検索対象").click();
            harness.run_steps(3);
            harness.get_by_label("文字起こし").click();
            harness.run_steps(3);
            assert_eq!(*harness.state(), TargetChoice::Only(SourceKind::Transcript));
            assert_eq!(
                harness.state().to_target(),
                SearchTarget::Only(vec![SourceKind::Transcript])
            );
            harness.get_by_label("検索対象").click();
            harness.run_steps(3);
            harness.snapshot(if dark {
                "transcript_search_target_dark"
            } else {
                "transcript_search_target_light"
            });
            snapshots.extend(harness.take_snapshot_results());
        }
        snapshots.unwrap();
    }
}

#[cfg(test)]
#[test]
fn editor_archive_global_search_representative_support() {
    for supported in [false, true] {
        crate::susie_loader::with_editor_test_support(supported, || {
            let name = format!("C:/book.zip{}x.psd", crate::search_norm::ZIP_ENTRY_SEP);
            assert_eq!(
                image_representative_from_hit(&name, IndexKind::Image).is_some(),
                supported
            );
            assert!(image_representative_from_hit("C:/x.psd", IndexKind::Image).is_some());
        });
    }
}
